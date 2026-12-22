package main

// Our relay is free for 14 days from the first time a device connects to it; after that it
// takes the lifetime license, an in-app purchase. Anyone can instead run a relay of their own,
// which costs nothing and never asks us. Notifications are free either way.
//
// Each of our relays asks us about each device that connects (iroh-relay's access.http: a POST
// with X-Iroh-Endpoint-Id, answered "true" to let it in), through a gate next to it (access.go,
// `mau-push access`) that remembers what we said. The relay on this server asks on accessAddr,
// which only it reaches: Caddy never routes there. Our other relays ask over HTTPS, at
// remoteAccessPath with the secret they share with us (MAU_ACCESS_SECRET); without it that path
// answers nothing.
//
// The phone tells us about its license, signed with its key like a host's push requests:
//
// POST /mau-push/v1/license {"transaction":"<StoreKit JWS>","hosts":["<hex>",…]}
// → 200 {"ok":true,"licensed":true|false,"trial_ends":<unix, 0 before its first connection>,
//        "enforced":true|false,"until":<unix: a license that ends, else left out>}
//
// "transaction" (optional) is the purchase as the App Store signed it; it licenses the phone
// and the hosts it names. "rustore" (optional, newer) is an Android phone's purchase in RuStore,
// checked with RuStore's API (rustore.go), and licenses the same way; a server from before it
// ignores the field and answers as to a phone without a purchase. Without it, a licensed phone's hosts join its license, and anyone
// learns where their trial stands. A phone without a purchase asks the same way: its hosts join
// its license if it has one (a grant, a purchase, or a host's group it joined), never license it.
//
// A host names its paired phones the same way, signed with its own key:
// {"phones":["<hex>",…]}. If the host is licensed, they join its license: a phone paired with a
// licensed computer rides its license. The proof of pairing is the host's signature: knowing a
// host's endpoint id (which is not secret) gets a phone nothing, as a request naming a host
// adds that host to the signer's license, never the signer to the host's. A license covers at most maxLicenseEndpoints devices; a
// device under another license stays there. A purchase from Apple's sandbox covers the relay
// for sandboxLicense; a refunded one ends its license for good. We learn of a refund only
// when a phone sends the refunded transaction (StoreKit hands the app the revoked one), not
// from Apple's server notifications.
//
// POST /mau-push/v1/license {"release":true}, signed with a key the phone is about to throw
// away (Forget, pairing with another computer), takes that key off its license, so that the
// new key it pairs with next has its place. Only the key's holder can sign it, so nobody can
// drop another's device; everything else in the request is ignored then. Apps from before it
// never send it; a server from before it reads it as a plain question.
//
// The owner grants licenses by hand (admin.go: grant, revoke, list, over a socket only root on
// this server reaches; push/license runs them from the Mac). A grant is a license like a
// purchase, for good or until a date: its device's group grows into it the same way.
//
// What our server keeps for this is in the privacy policy: each device's public key and its
// first and last connection, and a license's transaction id and devices. It is the one place
// where an identifier (a public key) leaves the phone, and it says nothing about the person.

import (
	"cmp"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/sha256"
	"crypto/subtle"
	"crypto/x509"
	_ "embed"
	"encoding/asn1"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"math/big"
	"net/http"
	"slices"
	"strings"
	"time"
)

const (
	accessAddr  = "127.0.0.1:3351"
	accessPath  = "/access"
	licensePath = "/mau-push/v1/license"
	// Where our other relays' gates ask, through Caddy, with MAU_ACCESS_SECRET.
	remoteAccessPath = "/mau-push/v1/access"
	// What the access answer says in a header: whether past-trial devices are kept out now.
	// The gates fall back on it when they cannot ask (access.go).
	enforcedHeader = "Mau-Enforced"

	// The app's words before the first connection (ios/App/RootView.swift,
	// RelayLicenseViews.swift), the App Store listing and the privacy policy must say the
	// same length: change them together.
	trialLength = 14 * 24 * time.Hour
	// One person's phones and hosts; a license passed around fills up.
	maxLicenseEndpoints = 20
	maxHostsPerRequest  = 16
	licenseRequestsHour = 60
	// A device without a license not seen for this long is forgotten: back after that, its
	// trial starts again.
	endpointIdle = 90 * 24 * time.Hour
	// A licensed device not seen for this long leaves its license, freeing its place (old
	// phones, hosts reinstalled with a new key); and when a license is full, one not seen for
	// slotIdle makes way for a new one.
	licensedIdle = 365 * 24 * time.Hour
	slotIdle     = 30 * 24 * time.Hour
	// Purchases in Apple's sandbox (TestFlight, App Review) are free: they cover the relay
	// this long, not for good.
	sandboxLicense = 30 * 24 * time.Hour
	// At most newEndpointsMinute new devices a minute are noted at the relay, so that a flood
	// of made-up keys (the relay token is in every host binary) fills the store only slowly.
	// A device that cannot be noted is refused, not let in: let in unnoted, its trial would
	// never start, and minting fresh keys would be free use for good. A real device refused in
	// a burst gets in when the relay client tries again a little later. At this rate a trial's
	// worth of new devices (about 403,000) stays under maxEndpoints, so a full store always
	// holds devices past their trial to forget (TestEndpointLimitsFit). The rest (about 97,000)
	// is room for licensed devices, which are never forgotten, and for those noted by a phone's
	// license request: past that, a flood lasting a whole trial leaves nothing to forget.
	newEndpointsMinute = 20
	// The relay's question carries only the device's key, so its budget is one for everyone,
	// and a flood can spend it. The phone's license request comes with an address: it notes
	// the phone and the hosts it names on a budget per address (this many an hour), so they
	// are known when they reach the relay.
	notedPerAddressHour = 20
)

// At most this many devices are kept (memory and state.json must stay bounded). When full,
// unlicensed devices that are past their trial (or have not started it) make way, those seen
// least lately first (store.roomLocked). Variables for the tests.
var (
	maxEndpoints = 500_000
	sweepBatch   = maxEndpoints / 100
)

//go:embed apple-root-ca-g3.pem
var appleRootPEM []byte

// Apple's marks on the certificates that sign App Store data: the leaf, and the intermediate.
var (
	oidAppStoreLeaf         = asn1.ObjectIdentifier{1, 2, 840, 113635, 100, 6, 11, 1}
	oidAppStoreIntermediate = asn1.ObjectIdentifier{1, 2, 840, 113635, 100, 6, 2, 1}
)

func appleRoots() *x509.CertPool {
	pool := x509.NewCertPool()
	if !pool.AppendCertsFromPEM(appleRootPEM) {
		panic("apple-root-ca-g3.pem: no certificate")
	}
	return pool
}

// storeTransaction is what we read of a StoreKit 2 transaction (JWSTransaction).
type storeTransaction struct {
	TransactionID         string `json:"transactionId"`
	OriginalTransactionID string `json:"originalTransactionId"`
	BundleID              string `json:"bundleId"`
	ProductID             string `json:"productId"`
	PurchaseDate          int64  `json:"purchaseDate"`
	SignedDate            int64  `json:"signedDate"`
	RevocationDate        int64  `json:"revocationDate,omitempty"`
	Environment           string `json:"environment"`
}

// verifyTransaction checks that the App Store signed jws (its certificate chain up to roots,
// with Apple's marks, and the ES256 signature) and returns what it says. The chain is checked
// as of the signing date, which the signature covers: a purchase restored years later still
// verifies.
func verifyTransaction(jws string, roots *x509.CertPool) (*storeTransaction, error) {
	parts := strings.Split(jws, ".")
	if len(parts) != 3 {
		return nil, errors.New("not a JWS")
	}
	enc := base64.RawURLEncoding
	hb, err1 := enc.DecodeString(parts[0])
	pb, err2 := enc.DecodeString(parts[1])
	sig, err3 := enc.DecodeString(parts[2])
	if err := errors.Join(err1, err2, err3); err != nil {
		return nil, fmt.Errorf("JWS encoding: %w", err)
	}
	var header struct {
		Alg string   `json:"alg"`
		X5C []string `json:"x5c"`
	}
	if err := json.Unmarshal(hb, &header); err != nil {
		return nil, fmt.Errorf("JWS header: %w", err)
	}
	if header.Alg != "ES256" || len(header.X5C) < 2 || len(header.X5C) > 4 || len(sig) != 64 {
		return nil, errors.New("JWS: not ES256 with a certificate chain")
	}
	var tx storeTransaction
	if err := json.Unmarshal(pb, &tx); err != nil {
		return nil, fmt.Errorf("JWS payload: %w", err)
	}
	certs := make([]*x509.Certificate, len(header.X5C))
	for i, c := range header.X5C {
		der, err := base64.StdEncoding.DecodeString(c)
		if err != nil {
			return nil, fmt.Errorf("x5c[%d]: %w", i, err)
		}
		if certs[i], err = x509.ParseCertificate(der); err != nil {
			return nil, fmt.Errorf("x5c[%d]: %w", i, err)
		}
	}
	inter := x509.NewCertPool()
	for _, c := range certs[1:] {
		inter.AddCert(c)
	}
	chains, err := certs[0].Verify(x509.VerifyOptions{
		Roots:         roots,
		Intermediates: inter,
		CurrentTime:   time.UnixMilli(tx.SignedDate),
		KeyUsages:     []x509.ExtKeyUsage{x509.ExtKeyUsageAny},
	})
	if err != nil {
		return nil, fmt.Errorf("certificate chain: %w", err)
	}
	ok := false
	for _, chain := range chains {
		if len(chain) >= 3 && hasExtension(chain[0], oidAppStoreLeaf) && hasExtension(chain[1], oidAppStoreIntermediate) {
			ok = true
		}
	}
	if !ok {
		return nil, errors.New("certificate chain: not the App Store's")
	}
	pub, isEC := certs[0].PublicKey.(*ecdsa.PublicKey)
	if !isEC || pub.Curve != elliptic.P256() {
		return nil, errors.New("signing key: not P-256")
	}
	sum := sha256.Sum256([]byte(parts[0] + "." + parts[1]))
	r, s := new(big.Int).SetBytes(sig[:32]), new(big.Int).SetBytes(sig[32:])
	if !ecdsa.Verify(pub, sum[:], r, s) {
		return nil, errors.New("JWS signature does not verify")
	}
	return &tx, nil
}

func hasExtension(c *x509.Certificate, oid asn1.ObjectIdentifier) bool {
	for _, e := range c.Extensions {
		if e.Id.Equal(oid) {
			return true
		}
	}
	return false
}

func validEndpointID(id string) bool {
	if len(id) != 64 {
		return false
	}
	_, err := hex.DecodeString(id)
	return err == nil
}

// access answers the relay on this server: may this device connect? (See admitDevice.)
func (s *server) access(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path != accessPath || r.Method != http.MethodPost {
		http.Error(w, "false", http.StatusNotFound)
		return
	}
	s.admitDevice(w, r)
}

// remoteAccess answers our other relays' gates, which ask over HTTPS with the secret we share.
// Without one (MAU_ACCESS_SECRET unset) there is nothing here; a wrong one gets nothing either:
// the answer notes the device, so nobody else may ask.
func (s *server) remoteAccess(w http.ResponseWriter, r *http.Request) {
	if s.accessSecret == "" {
		reply(w, http.StatusNotFound, result{Reason: "NotFound"})
		return
	}
	if r.Method != http.MethodPost {
		w.Header().Set("Allow", http.MethodPost)
		reply(w, http.StatusMethodNotAllowed, result{Reason: "MethodNotAllowed"})
		return
	}
	if subtle.ConstantTimeCompare([]byte(r.Header.Get("Authorization")), []byte("Bearer "+s.accessSecret)) != 1 {
		if ip := clientIP(r); s.limit.allow(limit{"access-auth-log:" + ip, 1, time.Minute}) {
			log.Printf("relay access from %s refused: not our secret", ip)
		}
		http.Error(w, "false", http.StatusUnauthorized)
		return
	}
	s.admitDevice(w, r)
}

// admitDevice: may the device in X-Iroh-Endpoint-Id connect? Each answer also notes the
// device, so its first connection starts its trial; one that cannot be noted (too many new
// ones this minute, or the store full) is refused. Until enforced, every device gets in.
func (s *server) admitDevice(w http.ResponseWriter, r *http.Request) {
	w.Header().Set(enforcedHeader, map[bool]string{true: "1", false: "0"}[s.enforce])
	id := strings.ToLower(r.Header.Get("X-Iroh-Endpoint-Id"))
	if !validEndpointID(id) {
		http.Error(w, "false", http.StatusBadRequest)
		return
	}
	add := s.state.knownEndpoint(id) || s.limit.allow(limit{"new-endpoints", newEndpointsMinute, time.Minute})
	ok, noted := s.state.admit(id, trialLength, add)
	if !noted {
		if s.limit.allow(limit{"busy-log", 1, time.Minute}) {
			if add {
				log.Printf("relay: new devices refused: the store is full (%d) and nothing to forget", maxEndpoints)
			} else {
				log.Printf("relay: new devices refused: more than %d a minute", newEndpointsMinute)
			}
		}
		if s.enforce {
			http.Error(w, "false", http.StatusTooManyRequests)
			return
		}
	}
	if !ok && s.enforce {
		if s.limit.allow(limit{"refused:" + id, 1, time.Hour}) {
			log.Printf("relay refused %s: no license, trial over", id[:12])
		}
		http.Error(w, "false", http.StatusForbidden)
		return
	}
	w.Write([]byte("true"))
}

type licenseRequest struct {
	Transaction string `json:"transaction,omitempty"`
	// An Android phone's purchase in RuStore (rustore.go), instead of a transaction.
	RuStore *rustorePurchase `json:"rustore,omitempty"`
	Hosts   []string         `json:"hosts,omitempty"`
	// From a host: the phones paired with it.
	Phones []string `json:"phones,omitempty"`
	// The signing key leaves its license (it is being thrown away).
	Release bool `json:"release,omitempty"`
}

type licenseReply struct {
	OK        bool   `json:"ok"`
	Reason    string `json:"reason,omitempty"`
	Licensed  bool   `json:"licensed"`
	TrialEnds int64  `json:"trial_ends"`
	Enforced  bool   `json:"enforced"`
	// When the license ends (unix), for one that does; 0 (left out) for one for good.
	Until int64 `json:"until,omitempty"`
}

func (s *server) handleLicense(w http.ResponseWriter, body []byte, who caller) {
	answer := func(code int, reason string) {
		licensed, trialEnds, until := s.state.standing(who.mac, trialLength)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(code)
		json.NewEncoder(w).Encode(licenseReply{OK: code == http.StatusOK, Reason: reason, Licensed: licensed, TrialEnds: trialEnds, Enforced: s.enforce, Until: until})
	}
	if who.mac == "" {
		reply(w, http.StatusUnauthorized, result{Reason: "Unsigned"})
		return
	}
	if !s.limit.allow(append(who.perAddress("lic-ip", 4*licenseRequestsHour, time.Hour), limit{"lic:" + who.mac, licenseRequestsHour, time.Hour})...) {
		reply(w, http.StatusTooManyRequests, result{Reason: "RateLimited"})
		return
	}
	var req licenseRequest
	if err := json.Unmarshal(body, &req); err != nil || len(req.Hosts) > maxHostsPerRequest || len(req.Phones) > maxHostsPerRequest {
		reply(w, http.StatusBadRequest, result{Reason: "BadJSON"})
		return
	}
	if req.Release {
		if lic := s.state.release(who.mac); lic != "" {
			log.Printf("license …%s: %s left it", last4(lic), who.short())
		}
		answer(http.StatusOK, "")
		return
	}
	// The signer first, then the devices paired with it: hosts a phone names, phones a host
	// names. They join the signer's license if it has one; naming never licenses the signer.
	ids := []string{who.mac}
	for _, h := range append(req.Hosts, req.Phones...) {
		if h = strings.ToLower(h); validEndpointID(h) && !slices.Contains(ids, h) {
			ids = append(ids, h)
		}
	}
	for _, id := range ids {
		if !s.state.knownEndpoint(id) && s.limit.allow(who.perAddress("note-ip", notedPerAddressHour, time.Hour)...) {
			s.state.note(id, trialLength)
		}
	}
	license := s.state.licenseOf(who.mac)
	// Why the answer leaves out part of the request, when it still answers in full otherwise.
	partly := ""
	if req.Transaction != "" {
		tx, err := verifyTransaction(req.Transaction, s.roots)
		if err == nil && (tx.BundleID != s.topic || tx.ProductID != s.product) {
			err = fmt.Errorf("transaction for %s %s", tx.BundleID, tx.ProductID)
		}
		if err == nil && tx.OriginalTransactionID == "" {
			err = errors.New("transaction without an id")
		}
		if err == nil && tx.Environment != "Production" && tx.Environment != "Sandbox" {
			err = fmt.Errorf("transaction from %q", tx.Environment)
		}
		if err == nil && tx.RevocationDate != 0 {
			if n := s.state.revoke(tx.OriginalTransactionID, tx.RevocationDate/1000); n > 0 {
				log.Printf("license …%s refunded: %d device(s) left it", last4(tx.OriginalTransactionID), n)
			}
			err = errors.New("transaction refunded")
		}
		// The purchase's transaction from before the refund still verifies: it must not
		// bring the license back. One the App Store signed after the refund, without a
		// revocation, means Apple took the refund back.
		if at := s.state.revoked(tx.OriginalTransactionID); err == nil && at != 0 {
			if tx.SignedDate/1000 > at {
				s.state.unrevoke(tx.OriginalTransactionID)
				log.Printf("license …%s: refund taken back", last4(tx.OriginalTransactionID))
			} else {
				err = errors.New("transaction refunded before")
			}
		}
		if err != nil {
			log.Printf("license from %s refused: %v", who.short(), err)
			answer(http.StatusBadRequest, "BadTransaction")
			return
		}
		license = tx.OriginalTransactionID
		s.state.addLicense(license, tx, sandboxLicense)
	} else if req.RuStore != nil {
		id, err := s.takeRuStore(req.RuStore, who)
		switch {
		case errors.Is(err, errStoreUnreachable):
			// Neither taken nor refused: the rest is answered as a plain question, and the
			// phone keeps the purchase and sends it again.
			if s.limit.allow(limit{"rustore-log", 1, time.Minute}) {
				log.Printf("license from %s: RuStore purchase not checked: %v", who.short(), err)
			}
			partly = "StoreUnreachable"
		case err != nil:
			log.Printf("license from %s refused: RuStore: %v", who.short(), err)
			answer(http.StatusBadRequest, "BadTransaction")
			return
		default:
			license = id
		}
	}
	if license != "" {
		// The phone first: hosts that don't fit don't keep it out.
		added, err := s.state.bind(license, ids[:1], maxLicenseEndpoints, slotIdle)
		if err != nil {
			answer(http.StatusForbidden, "TooManyDevices")
			return
		}
		more, err := s.state.bind(license, ids[1:], maxLicenseEndpoints, slotIdle)
		if added+more > 0 {
			log.Printf("license …%s: %d device(s) added by %s", last4(license), added+more, who.short())
		}
		if err != nil {
			answer(http.StatusOK, cmp.Or(partly, "SomeHostsLeftOut"))
			return
		}
	}
	answer(http.StatusOK, partly)
}

func last4(s string) string {
	if len(s) <= 4 {
		return s
	}
	return s[len(s)-4:]
}
