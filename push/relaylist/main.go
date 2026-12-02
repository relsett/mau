// Command relaylist signs the list of our relays that phones and hosts fetch
// (/mau-push/v1/relays, core/src/relays.rs), so a relay can be added, moved or taken out
// without a new app or host. push/relays runs it; see there.
//
//	relaylist keygen KEYFILE        a new signing key (refuses to overwrite one); prints its public half
//	relaylist pubkey KEYFILE        the public half, for LIST_KEY in core/src/relays.rs
//	relaylist sign KEYFILE LIST     the signed document for LIST (relay/relays.json), on stdout
//	relaylist verify PUBKEY DOC     checks a signed document; prints its list
//
// The key file holds the 32-byte Ed25519 seed as hex, readable only by its owner. It never
// goes into the repository and is never printed.
package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/url"
	"os"
	"strings"
	"time"
)

// prefix keeps a signature over a list from meaning anything else.
const prefix = "mau-relays-v1\n"

// maxRelays is as many as core takes.
const maxRelays = 16

// builtIn is the relay apps and hosts from before the list know, the only one they use: a
// list that does not start with it leaves them behind (sign warns).
const builtIn = "https://relay.driftstatic.com/"

// Relay is one of ours: its address, its pinned IPv4 (used when DNS gives none that works),
// and its token when it is not the one built into the apps (the list is public: a token here
// is no secret).
type Relay struct {
	URL   string `json:"url"`
	IP    string `json:"ip,omitempty"`
	Token string `json:"token,omitempty"`
}

// List is what is signed: our relays, the first first, and when it was signed (a list older
// than the one a phone has is ignored).
type List struct {
	Issued int64   `json:"issued"`
	Relays []Relay `json:"relays"`
}

// Signed is the document served: the list as it was signed, and the signature.
type Signed struct {
	List string `json:"list"`
	Sig  string `json:"sig"`
}

// now is swapped in tests.
var now = time.Now

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "relaylist:", err)
		os.Exit(1)
	}
}

func run(args []string) error {
	switch {
	case len(args) == 2 && args[0] == "keygen":
		pub, err := keygen(args[1])
		if err != nil {
			return err
		}
		fmt.Println(pub)
	case len(args) == 2 && args[0] == "pubkey":
		key, err := readKey(args[1])
		if err != nil {
			return err
		}
		fmt.Println(hex.EncodeToString(key.Public().(ed25519.PublicKey)))
	case len(args) == 3 && args[0] == "sign":
		key, err := readKey(args[1])
		if err != nil {
			return err
		}
		text, err := os.ReadFile(args[2])
		if err != nil {
			return err
		}
		doc, err := sign(key, text)
		if err != nil {
			return err
		}
		fmt.Println(string(doc))
	case len(args) == 3 && args[0] == "verify":
		text, err := os.ReadFile(args[2])
		if err != nil {
			return err
		}
		list, err := verify(args[1], text)
		if err != nil {
			return err
		}
		out, _ := json.MarshalIndent(list, "", "  ")
		fmt.Println(string(out))
	default:
		return errors.New("usage: relaylist keygen KEYFILE | pubkey KEYFILE | sign KEYFILE LIST | verify PUBKEY DOC")
	}
	return nil
}

// keygen writes a new key to path, readable only by its owner, and returns its public half.
func keygen(path string) (string, error) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		return "", err
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return "", fmt.Errorf("%s: %w (a key is for good: remove it yourself to start over)", path, err)
	}
	if _, err := fmt.Fprintln(f, hex.EncodeToString(priv.Seed())); err != nil {
		f.Close()
		return "", err
	}
	return hex.EncodeToString(pub), f.Close()
}

func readKey(path string) (ed25519.PrivateKey, error) {
	info, err := os.Stat(path)
	if err != nil {
		return nil, err
	}
	if info.Mode().Perm()&0o077 != 0 {
		return nil, fmt.Errorf("%s: readable by others; chmod 600 it", path)
	}
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	seed, err := hex.DecodeString(strings.TrimSpace(string(text)))
	if err != nil || len(seed) != ed25519.SeedSize {
		return nil, fmt.Errorf("%s: not a key (64 hex characters)", path)
	}
	return ed25519.NewKeyFromSeed(seed), nil
}

// sign checks the list in text ({"relays": [...]}) and returns the signed document, issued now.
func sign(key ed25519.PrivateKey, text []byte) ([]byte, error) {
	var in struct {
		Relays []Relay `json:"relays"`
	}
	if err := json.Unmarshal(text, &in); err != nil {
		return nil, fmt.Errorf("the list: %w", err)
	}
	list := List{Issued: now().Unix(), Relays: in.Relays}
	if err := check(list); err != nil {
		return nil, err
	}
	if list.Relays[0].URL != builtIn {
		fmt.Fprintf(os.Stderr, "warning: %s is not first: apps and hosts from before the list use only it, and a host from before on it loses the phones that follow the list\n", builtIn)
	}
	body, err := json.Marshal(list)
	if err != nil {
		return nil, err
	}
	sig := ed25519.Sign(key, append([]byte(prefix), body...))
	return json.MarshalIndent(Signed{List: string(body), Sig: hex.EncodeToString(sig)}, "", "  ")
}

// verify checks doc against the public key (hex) and returns its list.
func verify(pubHex string, doc []byte) (List, error) {
	var list List
	pub, err := hex.DecodeString(strings.TrimSpace(pubHex))
	if err != nil || len(pub) != ed25519.PublicKeySize {
		return list, errors.New("not a public key (64 hex characters)")
	}
	var s Signed
	if err := json.Unmarshal(doc, &s); err != nil {
		return list, fmt.Errorf("not a signed list: %w", err)
	}
	sig, err := hex.DecodeString(s.Sig)
	if err != nil || !ed25519.Verify(pub, append([]byte(prefix), s.List...), sig) {
		return list, errors.New("bad signature")
	}
	if err := json.Unmarshal([]byte(s.List), &list); err != nil {
		return list, err
	}
	return list, check(list)
}

// check: what core takes (core/src/relays.rs, verify). At least one relay and at most
// maxRelays, each an https address with a host and no query, named once (by host, any case,
// and port), its pin a dotted IPv4 address a public host may have.
func check(list List) error {
	if len(list.Relays) == 0 || len(list.Relays) > maxRelays {
		return fmt.Errorf("a list has 1 to %d relays", maxRelays)
	}
	seen := map[string]bool{}
	for _, r := range list.Relays {
		u, err := url.Parse(r.URL)
		if err != nil || u.Scheme != "https" || u.Hostname() == "" || u.RawQuery != "" || u.Fragment != "" || u.User != nil {
			return fmt.Errorf("%q: a relay address is https://host[:port]/", r.URL)
		}
		if !strings.HasSuffix(r.URL, "/") || r.URL != strings.ToLower(r.URL) || u.Port() == "443" {
			return fmt.Errorf("%q: write it as core does: lower case, no :443, ending in /", r.URL)
		}
		if seen[u.Host+u.Path] {
			return fmt.Errorf("%q: listed twice", r.URL)
		}
		seen[u.Host+u.Path] = true
		if r.IP != "" && !publicIPv4(r.IP) {
			return fmt.Errorf("%q: the pin %q is not a public IPv4 address", r.URL, r.IP)
		}
	}
	return nil
}

// publicIPv4: four dotted numbers, none of the ranges core's plausible_v4 refuses (private,
// loopback, link-local, unspecified, CGNAT 100.64/10, the 198.18/15 VPNs use for fake IPs).
func publicIPv4(s string) bool {
	if strings.Count(s, ".") != 3 || strings.ContainsAny(s, ":") {
		return false
	}
	ip := net.ParseIP(s).To4()
	if ip == nil {
		return false
	}
	return !(ip.IsPrivate() || ip.IsLoopback() || ip.IsUnspecified() || ip.IsLinkLocalUnicast() ||
		ip[0] == 100 && ip[1]&0xc0 == 64 || ip[0] == 198 && ip[1]&0xfe == 18)
}
