package main

// The owner's tools for our relays' license: grant a device a license (for good or until a
// date), revoke a grant, and list who has what. They are served on a unix socket in the
// service's RuntimeDirectory (/run/mau-push, mode 0700), which only this service and root
// reach: whoever can grant has root on the server already. push/license runs them over ssh:
//
//	POST /grant  {"id":"<device hex>","until":"2027-06-30"}  (until left out: for good; for a
//	             device already in a grant's group, that grant's end, the whole group's)
//	POST /revoke {"id":"<device hex, or a grant's id>"}
//	GET  /list[?id=<device hex, or a license's id>]
//
// A grant is a license like a purchase: the device's group grows into it (the phone's hosts,
// the host's phones, up to maxLicenseEndpoints). The answers are text, for a person.

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"strings"
	"time"
)

const adminSocket = "admin.sock"

// serveAdmin listens on the socket at path (one left by an earlier run is replaced).
func (s *server) serveAdmin(path string) error {
	_ = os.Remove(path)
	l, err := net.Listen("unix", path)
	if err != nil {
		return err
	}
	if err := os.Chmod(path, 0o600); err != nil {
		l.Close()
		return err
	}
	srv := &http.Server{Handler: http.HandlerFunc(s.admin), ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 10 * time.Second, WriteTimeout: 30 * time.Second}
	return srv.Serve(l)
}

type adminRequest struct {
	ID    string `json:"id"`
	Until string `json:"until,omitempty"`
}

func (s *server) admin(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	fail := func(code int, format string, a ...any) {
		w.WriteHeader(code)
		fmt.Fprintf(w, format+"\n", a...)
	}
	var req adminRequest
	if r.Method == http.MethodPost {
		body, err := io.ReadAll(io.LimitReader(r.Body, 4096))
		if err != nil || json.Unmarshal(body, &req) != nil {
			fail(http.StatusBadRequest, "not a request")
			return
		}
	} else {
		req.ID = r.URL.Query().Get("id")
	}
	req.ID = strings.ToLower(strings.TrimSpace(req.ID))
	switch {
	case r.URL.Path == "/grant" && r.Method == http.MethodPost:
		if !validEndpointID(req.ID) {
			fail(http.StatusBadRequest, "%q is not a device id (64 hex characters: `mau license` on a computer, Settings → Relays on a phone)", req.ID)
			return
		}
		until, err := grantEnd(req.Until)
		if err != nil {
			fail(http.StatusBadRequest, "%v", err)
			return
		}
		license, err := s.state.grant(req.ID, until, newGrantID)
		if errors.Is(err, errPurchased) {
			fail(http.StatusConflict, "%s is licensed by a purchase (%s): nothing to grant", short(req.ID), license)
			return
		}
		if err != nil {
			fail(http.StatusInternalServerError, "%v", err)
			return
		}
		s.state.save()
		log.Printf("license %s granted to %s %s", license, short(req.ID), ends(until))
		n := 0
		if v := s.state.licenses(license); len(v) == 1 {
			n = len(v[0].Devices)
		}
		// A device in a group under a grant: the whole group's grant changes, and says so.
		fmt.Fprintf(w, "%s: %s, %s (its group: %d device(s))\n", short(req.ID), license, ends(until), n)
	case r.URL.Path == "/revoke" && r.Method == http.MethodPost:
		if req.ID == "" {
			fail(http.StatusBadRequest, "revoke what? a device id or a grant's id")
			return
		}
		license, n, err := s.state.revokeGrant(req.ID)
		if err != nil {
			fail(http.StatusConflict, "%s: %v", short(req.ID), err)
			return
		}
		s.state.save()
		log.Printf("license %s revoked: %d device(s) left it", license, n)
		fmt.Fprintf(w, "%s revoked: %d device(s) left it\n", license, n)
	case r.URL.Path == "/list" && r.Method == http.MethodGet:
		s.list(w, req.ID)
	default:
		fail(http.StatusNotFound, "grant, revoke or list")
	}
}

// list writes the licenses (or the one `only` names) with their devices; for a device under
// none, where it stands.
func (s *server) list(w io.Writer, only string) {
	all := s.state.licenses(only)
	if only != "" && len(all) == 0 {
		e, known := s.state.device(only)
		switch {
		case !known:
			fmt.Fprintf(w, "%s: not known to the server\n", only)
		case e.First == 0:
			fmt.Fprintf(w, "%s: no license, not connected yet (its trial starts then)\n", only)
		default:
			fmt.Fprintf(w, "%s: no license, trial ends %s, last seen %s\n", only, day(e.First+int64(trialLength/time.Second)), day(e.Last))
		}
		return
	}
	if len(all) == 0 {
		fmt.Fprintln(w, "No licenses.")
		return
	}
	for _, l := range all {
		state := ""
		if !l.Holds {
			state = ", ended"
		}
		kind := map[string]string{grantEnv: "grant", "Production": "purchase", "Sandbox": "sandbox purchase"}[l.Env]
		fmt.Fprintf(w, "%s  %s since %s, %s%s, %d device(s)\n", l.ID, kind, day(l.Since), ends(l.Until), state, len(l.Devices))
		for _, d := range l.Devices {
			seen := "not connected yet"
			if d.Last != 0 {
				seen = "last seen " + day(d.Last)
			}
			fmt.Fprintf(w, "  %s  %s\n", d.ID, seen)
		}
	}
}

// grantEnd: the unix time a grant "until" day ends (the end of that day, UTC); 0 for "".
func grantEnd(until string) (int64, error) {
	if until == "" {
		return 0, nil
	}
	d, err := time.Parse(time.DateOnly, until)
	if err != nil {
		return 0, fmt.Errorf("%q is not a date (YYYY-MM-DD)", until)
	}
	end := d.Add(24 * time.Hour)
	if !end.After(now()) {
		return 0, fmt.Errorf("%s is past", until)
	}
	return end.Unix(), nil
}

func newGrantID() string {
	b := make([]byte, 8)
	rand.Read(b)
	return grantPrefix + hex.EncodeToString(b)
}

func ends(until int64) string {
	if until == 0 {
		return "for good"
	}
	return "until " + time.Unix(until-1, 0).UTC().Format(time.DateOnly)
}

func day(t int64) string {
	if t == 0 {
		return "-"
	}
	return time.Unix(t, 0).UTC().Format(time.DateOnly)
}

func short(id string) string {
	if len(id) > 12 {
		return id[:12]
	}
	return id
}
