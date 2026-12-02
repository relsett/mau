package main

import (
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// The test key (RFC 8032's first test vector), and the document core's tests check
// (core/src/relays.rs, `a_list_signed_by_the_go_tool_reads`).
const (
	testSeed = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60"
	testPub  = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
	testList = `{"relays":[{"url":"https://relay.example.com/","ip":"203.0.113.7"},{"url":"https://relay-2.example.com:8443/","token":"t"}]}`
	testDoc  = `{
  "list": "{\"issued\":1764670000,\"relays\":[{\"url\":\"https://relay.example.com/\",\"ip\":\"203.0.113.7\"},{\"url\":\"https://relay-2.example.com:8443/\",\"token\":\"t\"}]}",
  "sig": "a680b923bef407ba1ce972348ec635d6478357f7cadc1a54af6e03d6edf04775a095e9521da4c087ebe8eaf64acaffcfe24cc787274ed7742894f1cb4e394f0c"
}`
)

func testKey(t *testing.T) ed25519.PrivateKey {
	seed, _ := hex.DecodeString(testSeed)
	return ed25519.NewKeyFromSeed(seed)
}

func at(unix int64) func() {
	old := now
	now = func() time.Time { return time.Unix(unix, 0) }
	return func() { now = old }
}

func TestASignedListVerifies(t *testing.T) {
	defer at(1764670000)()
	doc, err := sign(testKey(t), []byte(testList))
	if err != nil {
		t.Fatal(err)
	}
	list, err := verify(testPub, doc)
	if err != nil {
		t.Fatal(err)
	}
	if list.Issued != 1764670000 || len(list.Relays) != 2 || list.Relays[0].IP != "203.0.113.7" || list.Relays[1].Token != "t" {
		t.Fatalf("got %+v", list)
	}
	// The document core's tests check is this one.
	if string(doc) != testDoc {
		t.Fatalf("the document changed: update testDoc here and in core/src/relays.rs:\n%s", doc)
	}
}

func TestAChangedListDoesNotVerify(t *testing.T) {
	defer at(1764670000)()
	doc, _ := sign(testKey(t), []byte(testList))
	var s Signed
	_ = json.Unmarshal(doc, &s)
	s.List = strings.Replace(s.List, "203.0.113.7", "203.0.113.8", 1)
	changed, _ := json.Marshal(s)
	if _, err := verify(testPub, changed); err == nil {
		t.Fatal("a changed list verified")
	}
	// Another key's signature does not do either.
	_, other, _ := ed25519.GenerateKey(nil)
	doc, _ = sign(other, []byte(testList))
	if _, err := verify(testPub, doc); err == nil {
		t.Fatal("another key's list verified")
	}
}

func TestOnlyWhatCoreTakesIsSigned(t *testing.T) {
	bad := []string{
		`{"relays":[]}`,
		`{"relays":[{"url":"http://relay.example.com/"}]}`,
		`{"relays":[{"url":"https://relay.example.com"}]}`,
		`{"relays":[{"url":"https://relay.example.com/?a=1"}]}`,
		`{"relays":[{"url":"https:///"}]}`,
		`{"relays":[{"url":"https://relay.example.com/","ip":"10.0.0.1"}]}`,
		`{"relays":[{"url":"https://relay.example.com/","ip":"2001:db8::1"}]}`,
		`{"relays":[{"url":"https://relay.example.com/"},{"url":"https://relay.example.com/"}]}`,
		`{"relays":[{"url":"https://Relay.example.com/"}]}`,
		`{"relays":[{"url":"https://relay.example.com:443/"}]}`,
		`{"relays":[{"url":"https://relay.example.com/","ip":"100.64.0.1"}]}`,
		`{"relays":[{"url":"https://relay.example.com/","ip":"198.18.0.5"}]}`,
		`{"relays":[{"url":"https://relay.example.com/","ip":"::ffff:203.0.113.7"}]}`,
		`not json`,
	}
	for _, text := range bad {
		if _, err := sign(testKey(t), []byte(text)); err == nil {
			t.Errorf("signed %s", text)
		}
	}
	many := `{"relays":[` + strings.Repeat(`{"url":"https://r.example.com/"},`, maxRelays) + `{"url":"https://last.example.com/"}]}`
	if _, err := sign(testKey(t), []byte(many)); err == nil {
		t.Error("signed too many")
	}
}

func TestAKeyIsMadeOnceAndKeptPrivate(t *testing.T) {
	path := filepath.Join(t.TempDir(), "key")
	pub, err := keygen(path)
	if err != nil {
		t.Fatal(err)
	}
	info, _ := os.Stat(path)
	if info.Mode().Perm() != 0o600 {
		t.Fatalf("mode %v", info.Mode().Perm())
	}
	if _, err := keygen(path); err == nil {
		t.Fatal("a key was written over")
	}
	key, err := readKey(path)
	if err != nil {
		t.Fatal(err)
	}
	if hex.EncodeToString(key.Public().(ed25519.PublicKey)) != pub {
		t.Fatal("another public half")
	}
	_ = os.Chmod(path, 0o644)
	if _, err := readKey(path); err == nil {
		t.Fatal("a key others can read was used")
	}
}

func TestTheListInTheRepoSigns(t *testing.T) {
	text, err := os.ReadFile("../../relay/relays.json")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := sign(testKey(t), text); err != nil {
		t.Fatal(err)
	}
}
