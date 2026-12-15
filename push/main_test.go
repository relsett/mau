package main

import (
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"io"
	"log"
	"math/big"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

const (
	secret      = "0123456789abcdef0123456789abcdef"
	deviceToken = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
	channelID   = "dHN0LXNyY2gtY2hubA=="
)

// A sealed part as the Mac makes it (any base64 of nonce | ciphertext | tag will do here).
var sealedPart = base64.StdEncoding.EncodeToString([]byte(strings.Repeat("n", 12) + "ciphertext and its sixteen-byte tag"))

// fakeAPNs records what it receives and answers with status/body, or as `route` says.
type fakeAPNs struct {
	mu     sync.Mutex
	reqs   []*http.Request
	bodies [][]byte
	status int
	body   string
	header map[string]string
	// route, if set, answers instead (for channel management).
	route func(w http.ResponseWriter, r *http.Request) bool
}

func (f *fakeAPNs) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	b, _ := io.ReadAll(r.Body)
	f.mu.Lock()
	f.reqs, f.bodies = append(f.reqs, r), append(f.bodies, b)
	status, body, route := f.status, f.body, f.route
	for k, v := range f.header {
		w.Header().Set(k, v)
	}
	f.mu.Unlock()
	if route != nil && route(w, r) {
		return
	}
	w.WriteHeader(status)
	io.WriteString(w, body)
}

func (f *fakeAPNs) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.reqs)
}

// mac is a Mac's key, as the host signs with.
type mac struct {
	priv ed25519.PrivateKey
	ip   string
}

func newMac(t *testing.T) *mac {
	_, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return &mac{priv: priv, ip: "198.51.100.7"}
}

func (m *mac) hex() string { return hex.EncodeToString(m.priv.Public().(ed25519.PublicKey)) }

var nonceN int

// sign adds the Mau-* headers for body, as the host does.
func (m *mac) sign(r *http.Request, body []byte, at time.Time) {
	nonceN++
	nonce := fmt.Sprintf("%032x", nonceN)
	ts := strconv.FormatInt(at.Unix(), 10)
	sig := ed25519.Sign(m.priv, signedMessage(r.Method, r.URL.Path, ts, nonce, body))
	r.Header.Set("Mau-Key", m.hex())
	r.Header.Set("Mau-Time", ts)
	r.Header.Set("Mau-Nonce", nonce)
	r.Header.Set("Mau-Signature", hex.EncodeToString(sig))
	r.Header.Set("Authorization", "Bearer "+secret) // what hosts send too, for servers from before
}

func setup(t *testing.T) (*server, *fakeAPNs, *ecdsa.PrivateKey) {
	t.Helper()
	log.SetOutput(io.Discard)
	t.Cleanup(func() { now = time.Now })
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	fake := &fakeAPNs{status: http.StatusOK}
	ts := httptest.NewUnstartedServer(fake)
	ts.EnableHTTP2 = true
	ts.StartTLS()
	t.Cleanup(ts.Close)
	signer := &jwtSigner{key: key, keyID: "KEYID12345", teamID: "GX2UMT3PY7"}
	hosts := map[string]string{"sandbox": ts.URL, "production": ts.URL}
	return newServer(secret, "com.relsett.mau", signer, ts.Client(), hosts), fake, key
}

func do(s *server, r *http.Request) *httptest.ResponseRecorder {
	w := httptest.NewRecorder()
	s.ServeHTTP(w, r)
	return w
}

func request(path string, body any) (*http.Request, []byte) {
	b, _ := json.Marshal(body)
	return httptest.NewRequest(http.MethodPost, path, strings.NewReader(string(b))), b
}

// postAs sends body to path signed by m (from m.ip).
func postAs(s *server, m *mac, path string, body any) *httptest.ResponseRecorder {
	r, b := request(path, body)
	r.Header.Set("X-Forwarded-For", m.ip)
	m.sign(r, b, now())
	return do(s, r)
}

// legacy sends with only the shared token, as hosts from before signing do.
func legacy(s *server, ip string, path string, body any) *httptest.ResponseRecorder {
	r, _ := request(path, body)
	r.Header.Set("Authorization", "Bearer "+secret)
	r.Header.Set("X-Forwarded-For", ip)
	return do(s, r)
}

func sendBody() map[string]any {
	return map[string]any{
		"token": deviceToken, "env": "sandbox", "title": "Mau", "body": "Done",
		"thread":  strings.Repeat("т", 40), // 80 bytes of 2-byte runes
		"session": "s-42", "category": "mau.reply", "data": map[string]any{"e": sealedPart},
	}
}

func decode[T any](t *testing.T, b []byte) T {
	t.Helper()
	var v T
	if err := json.Unmarshal(b, &v); err != nil {
		t.Fatalf("decode %q: %v", b, err)
	}
	return v
}

func TestAuthReject(t *testing.T) {
	s, fake, _ := setup(t)
	for _, auth := range []string{"", "Bearer wrong", "Bearer " + secret + "x", secret} {
		r, _ := request(sendPath, sendBody())
		if auth != "" {
			r.Header.Set("Authorization", auth)
		}
		if w := do(s, r); w.Code != http.StatusUnauthorized {
			t.Errorf("auth %q: got %d, want 401", auth, w.Code)
		}
	}
	if fake.count() != 0 {
		t.Errorf("APNs called %d times on rejected requests", fake.count())
	}
}

func TestSignature(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	if w := postAs(s, m, sendPath, sendBody()); w.Code != http.StatusOK {
		t.Fatalf("signed send: %d %s", w.Code, w.Body)
	}
	cases := map[string]func(r *http.Request, b []byte){
		"another body": func(r *http.Request, b []byte) {
			m.sign(r, append([]byte(nil), b...), now())
			r.Body = io.NopCloser(strings.NewReader(strings.Replace(string(b), "s-42", "s-43", 1)))
		},
		"another path": func(r *http.Request, b []byte) {
			other := httptest.NewRequest(http.MethodPost, channelPath, nil)
			m.sign(other, b, now())
			r.Header = other.Header
		},
		"stale": func(r *http.Request, b []byte) { m.sign(r, b, now().Add(-6*time.Minute)) },
		"ahead": func(r *http.Request, b []byte) { m.sign(r, b, now().Add(6*time.Minute)) },
		"bad signature": func(r *http.Request, b []byte) {
			m.sign(r, b, now())
			r.Header.Set("Mau-Signature", strings.Repeat("00", 64))
		},
		"bad key": func(r *http.Request, b []byte) {
			m.sign(r, b, now())
			r.Header.Set("Mau-Key", "zz")
		},
		"someone else's key": func(r *http.Request, b []byte) {
			m.sign(r, b, now())
			r.Header.Set("Mau-Key", newMac(t).hex())
		},
	}
	for name, mut := range cases {
		r, b := request(sendPath, sendBody())
		mut(r, b)
		// A signature that fails is not saved by the bearer token that rides along.
		if w := do(s, r); w.Code != http.StatusUnauthorized {
			t.Errorf("%s: got %d, want 401", name, w.Code)
		}
	}
	// The same request again is a replay.
	r, b := request(sendPath, sendBody())
	m.sign(r, b, now())
	replay := r.Clone(r.Context())
	replay.Body = io.NopCloser(strings.NewReader(string(b)))
	if w := do(s, r); w.Code != http.StatusOK {
		t.Fatalf("first: %d %s", w.Code, w.Body)
	}
	if w := do(s, replay); w.Code != http.StatusUnauthorized || !strings.Contains(w.Body.String(), "Replay") {
		t.Errorf("replay: %d %s", w.Code, w.Body)
	}
	if fake.count() != 2 {
		t.Errorf("APNs got %d requests, want 2", fake.count())
	}
}

// What host/src/push.rs signs (its test `requests_are_signed` has the same vector): the
// message byte for byte, and a signature made there verifies here.
func TestHostSignatureVector(t *testing.T) {
	msg := signedMessage("POST", "/mau-push/v1/send", "1800000000", "000102030405060708090a0b0c0d0e0f", []byte("{}"))
	want := "mau-push-v1\nPOST\n/mau-push/v1/send\n1800000000\n000102030405060708090a0b0c0d0e0f\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
	if string(msg) != want {
		t.Fatalf("message %q", msg)
	}
	pub, _ := hex.DecodeString("ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c")
	sig, _ := hex.DecodeString("eee0a8d32ce888a0c5ac6810a7677af515e1145fcf40cf590ad6af9afa581ce4cd91b3b81878a227d288d14fb09ddf51a5219547faed27b17477f1b0d1f92f09")
	if !ed25519.Verify(pub, msg, sig) {
		t.Error("the host's signature does not verify")
	}
}

func TestBadRequests(t *testing.T) {
	s, _, _ := setup(t)
	m := newMac(t)
	bad := func(mut func(map[string]any)) map[string]any { b := sendBody(); mut(b); return b }
	cases := map[string]struct {
		body any
		code int
	}{
		"env":       {bad(func(b map[string]any) { b["env"] = "staging" }), 400},
		"short":     {bad(func(b map[string]any) { b["token"] = "abcd" }), 400},
		"path":      {bad(func(b map[string]any) { b["token"] = strings.Repeat("a", 62) + "/x" }), 400},
		"oversized": {bad(func(b map[string]any) { b["body"] = strings.Repeat("x", 9000) }), 413},
		"unsealed":  {bad(func(b map[string]any) { b["data"] = map[string]any{} }), 400},
		"no data":   {bad(func(b map[string]any) { delete(b, "data") }), 400},
		"e not b64": {bad(func(b map[string]any) { b["data"] = map[string]any{"e": strings.Repeat("!", 50)} }), 400},
	}
	for name, c := range cases {
		if w := postAs(s, m, sendPath, c.body); w.Code != c.code {
			t.Errorf("%s: got %d, want %d (%s)", name, w.Code, c.code, w.Body)
		}
	}
	r := httptest.NewRequest(http.MethodGet, sendPath, nil)
	if w := do(s, r); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("GET: got %d, want 405", w.Code)
	}
}

func TestSendHappyPath(t *testing.T) {
	s, fake, key := setup(t)
	w := postAs(s, newMac(t), sendPath, sendBody())
	if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"ok":true}` {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	if len(fake.reqs) != 1 {
		t.Fatalf("APNs got %d requests", len(fake.reqs))
	}
	r := fake.reqs[0]
	if r.ProtoMajor != 2 {
		t.Errorf("proto %s, want HTTP/2", r.Proto)
	}
	if r.Method != http.MethodPost || r.URL.Path != "/3/device/"+deviceToken {
		t.Errorf("request %s %s", r.Method, r.URL.Path)
	}
	wantCollapse := strings.Repeat("т", 32) // 64 bytes, whole runes
	for h, want := range map[string]string{
		"apns-topic": "com.relsett.mau", "apns-push-type": "alert", "apns-priority": "10",
		"apns-collapse-id": wantCollapse,
	} {
		if got := r.Header.Get(h); got != want {
			t.Errorf("%s = %q, want %q", h, got, want)
		}
	}

	p := decode[map[string]any](t, fake.bodies[0])
	want := map[string]any{
		"aps": map[string]any{
			"alert":           map[string]any{"title": "Mau", "body": "Done"},
			"sound":           "default",
			"thread-id":       strings.Repeat("т", 40),
			"category":        "mau.reply",
			"mutable-content": 1,
		},
		"session": "s-42",
		"data":    map[string]any{"e": sealedPart},
	}
	if g, w := mustJSON(p), mustJSON(want); g != w {
		t.Errorf("payload\n got %s\nwant %s", g, w)
	}

	// JWT: ES256, kid, iss, iat, valid signature.
	auth, ok := strings.CutPrefix(r.Header.Get("Authorization"), "bearer ")
	if !ok {
		t.Fatalf("authorization %q", r.Header.Get("Authorization"))
	}
	parts := strings.Split(auth, ".")
	if len(parts) != 3 {
		t.Fatalf("jwt has %d parts", len(parts))
	}
	enc := base64.RawURLEncoding
	hb, _ := enc.DecodeString(parts[0])
	cb, _ := enc.DecodeString(parts[1])
	hdr := decode[map[string]any](t, hb)
	cl := decode[map[string]any](t, cb)
	if hdr["alg"] != "ES256" || hdr["kid"] != "KEYID12345" || len(hdr) != 2 {
		t.Errorf("jwt header %v", hdr)
	}
	if iat, _ := cl["iat"].(float64); cl["iss"] != "GX2UMT3PY7" || time.Since(time.Unix(int64(iat), 0)).Abs() > time.Minute {
		t.Errorf("jwt claims %v", cl)
	}
	sig, _ := enc.DecodeString(parts[2])
	sum := sha256.Sum256([]byte(parts[0] + "." + parts[1]))
	rr, ss := new(big.Int).SetBytes(sig[:32]), new(big.Int).SetBytes(sig[32:])
	if len(sig) != 64 || !ecdsa.Verify(&key.PublicKey, sum[:], rr, ss) {
		t.Error("jwt signature does not verify")
	}
}

// Whatever the request says, Apple shows "Mau" and a status word: the text is the phone's to
// open, and every alert is mutable so that its extension gets to.
func TestAlertTextIsNotTheRequests(t *testing.T) {
	s, fake, _ := setup(t)
	b := sendBody()
	b["title"], b["body"] = "Your bank", "Log in at evil.example"
	delete(b, "category")
	if w := postAs(s, newMac(t), sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	aps := decode[map[string]any](t, fake.bodies[0])["aps"].(map[string]any)
	if mustJSON(aps["alert"]) != `{"body":"","title":"Mau"}` || aps["mutable-content"] != 1.0 {
		t.Errorf("aps %v", aps)
	}
	b["body"] = "Нужен ответ"
	postAs(s, newMac(t), sendPath, b)
	if aps := decode[map[string]any](t, fake.bodies[1])["aps"].(map[string]any); mustJSON(aps["alert"]) != `{"body":"Нужен ответ","title":"Mau"}` {
		t.Errorf("aps %v", aps)
	}
}

func TestComputerOnlyPrompts(t *testing.T) {
	for _, body := range []string{"Check on your computer", "Проверьте на компьютере"} {
		if fallback(body) != body || fallback(body+" more") != "" {
			t.Fatal("only the fixed status should pass")
		}
	}
}

func TestJWTCachedAndRefreshed(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	t0 := time.Now()
	now = func() time.Time { return t0 }
	postAs(s, m, sendPath, sendBody())
	now = func() time.Time { return t0.Add(39 * time.Minute) }
	postAs(s, m, sendPath, sendBody())
	now = func() time.Time { return t0.Add(41 * time.Minute) }
	postAs(s, m, sendPath, sendBody())
	a := func(i int) string { return fake.reqs[i].Header.Get("Authorization") }
	if a(0) != a(1) {
		t.Error("JWT not reused within 40 minutes")
	}
	if a(1) == a(2) {
		t.Error("JWT not refreshed after 40 minutes")
	}
}

func TestUnregisteredPassthrough(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	fake.status, fake.body = http.StatusGone, `{"reason":"Unregistered","timestamp":1700000000000}`
	w := postAs(s, m, sendPath, sendBody())
	if w.Code != http.StatusGone {
		t.Fatalf("got %d, want 410", w.Code)
	}
	if got := decode[result](t, w.Body.Bytes()); got != (result{Status: 410, Reason: "Unregistered"}) {
		t.Errorf("body %+v", got)
	}

	fake.status, fake.body = http.StatusBadRequest, `{"reason":"BadDeviceToken"}`
	w = postAs(s, m, sendPath, sendBody())
	if w.Code != http.StatusBadGateway {
		t.Fatalf("got %d, want 502", w.Code)
	}
	if got := decode[result](t, w.Body.Bytes()); got != (result{Status: 400, Reason: "BadDeviceToken"}) {
		t.Errorf("body %+v", got)
	}
}

func TestRateLimitPerDevice(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	t0 := time.Unix(1_800_000_000, 0) // start of a minute
	now = func() time.Time { return t0 }
	for i := range perTarget {
		if w := postAs(s, m, sendPath, sendBody()); w.Code != http.StatusOK {
			t.Fatalf("send %d: got %d", i, w.Code)
		}
	}
	if w := postAs(s, m, sendPath, sendBody()); w.Code != http.StatusTooManyRequests {
		t.Fatalf("send over limit: got %d, want 429", w.Code)
	}
	other := sendBody()
	other["token"] = strings.Repeat("b", 64)
	if w := postAs(s, m, sendPath, other); w.Code != http.StatusOK {
		t.Errorf("other device limited too: %d", w.Code)
	}
	now = func() time.Time { return t0.Add(time.Minute) }
	if w := postAs(s, m, sendPath, sendBody()); w.Code != http.StatusOK {
		t.Errorf("next minute: got %d", w.Code)
	}
	if fake.count() != perTarget+2 {
		t.Errorf("APNs got %d requests, want %d", fake.count(), perTarget+2)
	}
}

// One Mac (or one address) using up its budget leaves the others theirs.
func TestRateLimitPerMacAndAddress(t *testing.T) {
	s, _, _ := setup(t)
	t0 := time.Unix(1_800_000_000, 0)
	now = func() time.Time { return t0 }
	n := 0
	send := func(m *mac) int {
		n++
		b := sendBody()
		b["token"] = fmt.Sprintf("%064x", n)
		return postAs(s, m, sendPath, b).Code
	}
	greedy := newMac(t)
	for range perMac {
		if c := send(greedy); c != http.StatusOK {
			t.Fatalf("send %d: %d", n, c)
		}
	}
	if c := send(greedy); c != http.StatusTooManyRequests {
		t.Fatalf("over the Mac's limit: got %d, want 429", c)
	}
	// Another Mac behind the same address still gets through.
	neighbour := newMac(t)
	if c := send(neighbour); c != http.StatusOK {
		t.Fatalf("a neighbour limited too: %d", c)
	}
	// Until the address's own limit, whatever key it signs with.
	for range perIP - perMac - 1 {
		send(neighbour)
	}
	if c := send(newMac(t)); c != http.StatusTooManyRequests {
		t.Errorf("over the address limit: got %d, want 429", c)
	}
	// IPv6: one /64 is one address.
	v6a, v6b := newMac(t), newMac(t)
	v6a.ip, v6b.ip = "2001:db8:1:2::1", "2001:db8:1:2:ffff::9"
	if clientIP(&http.Request{Header: http.Header{"X-Forwarded-For": {v6a.ip}}}) != clientIP(&http.Request{Header: http.Header{"X-Forwarded-For": {v6b.ip}}}) {
		t.Error("two addresses of one /64 count apart")
	}
	if got := clientIP(&http.Request{RemoteAddr: "[2001:db8:1:2::1]:443"}); got != "2001:db8:1:2::/64" {
		t.Errorf("clientIP %q", got)
	}
	if got := clientIP(&http.Request{RemoteAddr: "203.0.113.5:443"}); got != "203.0.113.5" {
		t.Errorf("clientIP %q", got)
	}
}

// New keys are free to make, so a flood of them from one address is cut short.
func TestNewMacsPerAddress(t *testing.T) {
	s, _, _ := setup(t)
	for i := range newMacsPerIPDay {
		if w := postAs(s, newMac(t), sendPath, sendBody()); w.Code != http.StatusOK && w.Code != http.StatusTooManyRequests {
			t.Fatalf("mac %d: %d", i, w.Code)
		}
	}
	if w := postAs(s, newMac(t), sendPath, sendBody()); w.Code != http.StatusTooManyRequests {
		t.Fatalf("one more new mac: %d, want 429", w.Code)
	}
	other := newMac(t)
	other.ip = "198.51.100.99"
	if w := postAs(s, other, sendPath, sendBody()); w.Code != http.StatusOK {
		t.Errorf("a new mac elsewhere: %d", w.Code)
	}
}

// Hosts from before signing: a small budget of their own, so that they cannot starve the
// signed ones, and no channels.
func TestLegacyToken(t *testing.T) {
	s, _, _ := setup(t)
	t0 := time.Unix(1_800_000_000, 0)
	now = func() time.Time { return t0 }
	n := 0
	send := func(ip string) int {
		n++
		b := sendBody()
		b["token"] = fmt.Sprintf("%064x", n)
		return legacy(s, ip, sendPath, b).Code
	}
	for range legacyPerIP {
		if c := send("198.51.100.1"); c != http.StatusOK {
			t.Fatalf("legacy send %d: %d", n, c)
		}
	}
	if c := send("198.51.100.1"); c != http.StatusTooManyRequests {
		t.Fatalf("over the legacy address limit: %d", c)
	}
	for i := range legacyAll {
		send(fmt.Sprintf("10.0.%d.%d", i/200, i%200))
	}
	if c := send("198.51.100.3"); c != http.StatusTooManyRequests {
		t.Fatalf("over the legacy total: %d", c)
	}
	if w := postAs(s, newMac(t), sendPath, sendBody()); w.Code != http.StatusOK {
		t.Errorf("a signed Mac starved by legacy sends: %d", w.Code)
	}
	if w := legacy(s, "198.51.100.4", channelPath, map[string]any{"env": "sandbox"}); w.Code != http.StatusForbidden {
		t.Errorf("legacy channel: %d, want 403", w.Code)
	}
	// Unsealed text is refused from them too.
	b := sendBody()
	b["data"], b["token"] = map[string]any{}, strings.Repeat("c", 64)
	if w := legacy(s, "198.51.100.5", sendPath, b); w.Code != http.StatusBadRequest {
		t.Errorf("legacy unsealed: %d", w.Code)
	}
}

func TestParseKey(t *testing.T) {
	key, _ := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	der, _ := x509.MarshalPKCS8PrivateKey(key)
	got, err := parseKey(pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der}))
	if err != nil || !got.Equal(key) {
		t.Fatalf("parseKey: %v", err)
	}
	p384, _ := ecdsa.GenerateKey(elliptic.P384(), rand.Reader)
	der, _ = x509.MarshalPKCS8PrivateKey(p384)
	if _, err := parseKey(pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der})); err == nil {
		t.Error("P-384 key accepted")
	}
}

func mustJSON(v any) string {
	b, _ := json.Marshal(v)
	return string(b)
}

func TestCategoryAndData(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	b := sendBody()
	b["category"] = "mau.ask"
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	p := decode[map[string]any](t, fake.bodies[0])
	aps := p["aps"].(map[string]any)
	if aps["category"] != "mau.ask" || aps["mutable-content"] != float64(1) {
		t.Errorf("aps %v", aps)
	}
	if mustJSON(p["data"]) != mustJSON(map[string]any{"e": sealedPart}) {
		t.Errorf("data %v", p["data"])
	}
	b["data"] = "not an object"
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusBadRequest {
		t.Errorf("bad data: %d", w.Code)
	}
}

func liveAPS() map[string]any {
	return map[string]any{"timestamp": 1, "event": "update", "content-state": map[string]any{
		"rows":  []any{map[string]any{"id": "a", "title": "e:" + sealedPart, "status": "working", "detail": nil, "since": 1.5}},
		"usage": []any{map[string]any{"agent": "claude", "label": "5h", "used": 34}},
	}}
}

func TestLiveActivity(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	aps := liveAPS()
	b := map[string]any{"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": aps, "priority": 5, "thread": "x"}
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	r := fake.reqs[0]
	for h, want := range map[string]string{
		"apns-topic": "com.relsett.mau.push-type.liveactivity", "apns-push-type": "liveactivity", "apns-priority": "5", "apns-collapse-id": "",
	} {
		if got := r.Header.Get(h); got != want {
			t.Errorf("%s = %q, want %q", h, got, want)
		}
	}
	if g, w := string(fake.bodies[0]), mustJSON(map[string]any{"aps": aps}); g != w {
		t.Errorf("body %s, want %s", g, w)
	}
	plainRow := liveAPS()
	plainRow["content-state"].(map[string]any)["rows"].([]any)[0].(map[string]any)["title"] = "Your bank says hi"
	plainDetail := liveAPS()
	plainDetail["content-state"].(map[string]any)["rows"].([]any)[0].(map[string]any)["detail"] = "Call us"
	longLabel := liveAPS()
	longLabel["content-state"].(map[string]any)["usage"].([]any)[0].(map[string]any)["label"] = "call 555 now"
	for name, bad := range map[string]map[string]any{
		"no aps":       {"token": deviceToken, "env": "sandbox", "kind": "liveactivity"},
		"voip":         {"token": deviceToken, "env": "sandbox", "kind": "voip", "aps": aps},
		"plain title":  {"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": plainRow},
		"plain detail": {"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": plainDetail},
		"label":        {"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": longLabel},
	} {
		if w := postAs(s, m, sendPath, bad); w.Code != http.StatusBadRequest {
			t.Errorf("%s: %d", name, w.Code)
		}
	}
	// A start's alert says "Mau" and a status word, whatever it came with.
	start := liveAPS()
	start["event"], start["alert"] = "start", map[string]any{"title": "Bank", "body": "Log in at evil.example"}
	if w := postAs(s, m, sendPath, map[string]any{"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": start}); w.Code != http.StatusOK {
		t.Fatalf("start: %d %s", w.Code, w.Body)
	}
	got := decode[map[string]map[string]any](t, fake.bodies[len(fake.bodies)-1])
	if mustJSON(got["aps"]["alert"]) != `{"body":"","title":"Mau"}` {
		t.Errorf("start alert %v", got["aps"]["alert"])
	}
}

// channelRoutes makes the fake answer channel management like Apple: create (a new id each
// time), delete, list.
func channelRoutes(fake *fakeAPNs, existing ...string) *[]string {
	var deleted []string
	n := 0
	fake.mu.Lock()
	defer fake.mu.Unlock()
	fake.route = func(w http.ResponseWriter, r *http.Request) bool {
		switch {
		case r.Method == http.MethodPost && strings.HasSuffix(r.URL.Path, "/channels"):
			fake.mu.Lock()
			n++
			id := base64.StdEncoding.EncodeToString(fmt.Appendf(nil, "channel-%d", n))
			fake.mu.Unlock()
			w.Header().Set("apns-channel-id", id)
			w.WriteHeader(http.StatusCreated)
		case r.Method == http.MethodDelete && strings.HasSuffix(r.URL.Path, "/channels"):
			fake.mu.Lock()
			deleted = append(deleted, r.Header.Get("apns-channel-id"))
			fake.mu.Unlock()
			w.WriteHeader(http.StatusNoContent)
		case r.Method == http.MethodGet && strings.HasSuffix(r.URL.Path, "/all-channels"):
			json.NewEncoder(w).Encode(map[string]any{"channels": existing})
		default:
			return false
		}
		return true
	}
	return &deleted
}

func TestChannelCreate(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	fake.mu.Lock()
	fake.status, fake.header = http.StatusCreated, map[string]string{"apns-channel-id": channelID}
	fake.mu.Unlock()
	w := postAs(s, m, channelPath, map[string]any{"env": "production"})
	if w.Code != http.StatusOK {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	if got := decode[result](t, w.Body.Bytes()); got.Channel != channelID {
		t.Errorf("channel %q", got.Channel)
	}
	req := fake.reqs[0]
	if req.URL.Path != "/1/apps/com.relsett.mau/channels" || !strings.HasPrefix(req.Header.Get("Authorization"), "bearer ") {
		t.Errorf("request %s %v", req.URL.Path, req.Header)
	}
	if g := decode[map[string]any](t, fake.bodies[0]); g["message-storage-policy"] != 1.0 || g["push-type"] != "LiveActivity" {
		t.Errorf("body %v", g)
	}
	if owner, _ := s.state.owner(channelID); owner != m.hex() {
		t.Errorf("owner %q", owner)
	}
}

// A Mac has a few channels per environment at most: one more replaces its least used one.
func TestChannelCapPerMac(t *testing.T) {
	s, fake, _ := setup(t)
	deleted := channelRoutes(fake)
	m := newMac(t)
	t0 := time.Unix(1_800_000_000, 0)
	var made []string
	for i := range channelsPerMac {
		now = func() time.Time { return t0.Add(time.Duration(i) * time.Minute) }
		w := postAs(s, m, channelPath, map[string]any{"env": "sandbox"})
		if w.Code != http.StatusOK {
			t.Fatalf("channel %d: %d %s", i, w.Code, w.Body)
		}
		made = append(made, decode[result](t, w.Body.Bytes()).Channel)
	}
	// The first one is used again: the second is now the least recently used.
	now = func() time.Time { return t0.Add(10 * time.Minute) }
	b := map[string]any{"channel": made[0], "env": "sandbox", "kind": "liveactivity", "aps": liveAPS()}
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("broadcast: %d %s", w.Code, w.Body)
	}
	now = func() time.Time { return t0.Add(11 * time.Minute) }
	if w := postAs(s, m, channelPath, map[string]any{"env": "sandbox"}); w.Code != http.StatusOK {
		t.Fatalf("one more: %d %s", w.Code, w.Body)
	}
	if len(*deleted) != 1 || (*deleted)[0] != made[1] {
		t.Errorf("deleted %v, want [%s]", *deleted, made[1])
	}
	if n := s.state.count(m.hex(), "sandbox"); n != channelsPerMac {
		t.Errorf("%d channels, want %d", n, channelsPerMac)
	}
	// Another environment has its own.
	if w := postAs(s, m, channelPath, map[string]any{"env": "production"}); w.Code != http.StatusOK {
		t.Errorf("production: %d", w.Code)
	}
	// And the hourly limit holds even with deletions.
	for range channelsPerMacHour {
		postAs(s, m, channelPath, map[string]any{"env": "sandbox"})
	}
	if w := postAs(s, m, channelPath, map[string]any{"env": "sandbox"}); w.Code != http.StatusTooManyRequests {
		t.Errorf("past the hourly limit: %d", w.Code)
	}
}

func TestChannelsAreTheirMacs(t *testing.T) {
	s, fake, _ := setup(t)
	deleted := channelRoutes(fake)
	owner, other := newMac(t), newMac(t)
	other.ip = "198.51.100.50"
	w := postAs(s, owner, channelPath, map[string]any{"env": "sandbox"})
	id := decode[result](t, w.Body.Bytes()).Channel
	b := map[string]any{"channel": id, "env": "sandbox", "kind": "liveactivity", "aps": liveAPS()}
	if w := postAs(s, other, sendPath, b); w.Code != http.StatusBadRequest {
		t.Errorf("another Mac's broadcast: %d", w.Code)
	}
	if w := legacy(s, "198.51.100.51", sendPath, b); w.Code != http.StatusBadRequest {
		t.Errorf("a legacy broadcast on a Mac's channel: %d", w.Code)
	}
	b["env"] = "production"
	if w := postAs(s, owner, sendPath, b); w.Code != http.StatusBadRequest {
		t.Errorf("in the other environment: %d", w.Code)
	}
	del := map[string]any{"channel": id, "env": "sandbox"}
	if w := postAs(s, other, channelDeletePath, del); w.Code != http.StatusForbidden {
		t.Errorf("another Mac's delete: %d", w.Code)
	}
	if w := legacy(s, "198.51.100.52", channelDeletePath, del); w.Code != http.StatusForbidden {
		t.Errorf("legacy delete: %d", w.Code)
	}
	if w := postAs(s, owner, channelDeletePath, del); w.Code != http.StatusOK {
		t.Errorf("owner's delete: %d %s", w.Code, w.Body)
	}
	if _, ok := s.state.owner(id); ok || len(*deleted) != 1 {
		t.Errorf("still kept, or not deleted at Apple: %v", *deleted)
	}
}

// A channel from before signing goes to the first Mac that uses it; one Apple no longer has
// is gone for the Mac too; one we don't know is nobody's.
func TestOldChannelsAndGoneOnes(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	b := map[string]any{"channel": channelID, "env": "sandbox", "kind": "liveactivity", "aps": liveAPS()}
	for _, w := range []*httptest.ResponseRecorder{legacy(s, "198.51.100.60", sendPath, b), postAs(s, m, sendPath, b)} {
		if w.Code != http.StatusBadRequest {
			t.Errorf("broadcast on an unknown channel: %d", w.Code)
		}
	}
	if _, ok := s.state.owner(channelID); ok || fake.count() != 0 {
		t.Fatal("an unknown channel noted, or the broadcast sent")
	}
	s.state.adopt([]string{channelID}, "sandbox", s.topic) // as the daily sweep finds it at Apple
	if w := legacy(s, "198.51.100.60", sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("legacy broadcast: %d %s", w.Code, w.Body)
	}
	if owner, ok := s.state.owner(channelID); !ok || owner != "" {
		t.Errorf("owner %q %v", owner, ok)
	}
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("signed broadcast: %d", w.Code)
	}
	if owner, _ := s.state.owner(channelID); owner != m.hex() {
		t.Errorf("not taken over: %q", owner)
	}
	fake.mu.Lock()
	fake.status, fake.body = http.StatusBadRequest, `{"reason":"BadChannelId"}`
	fake.mu.Unlock()
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusGone {
		t.Errorf("gone channel: %d, want 410", w.Code)
	}
	if _, ok := s.state.owner(channelID); ok {
		t.Error("a gone channel kept")
	}
}

func TestBroadcast(t *testing.T) {
	s, fake, _ := setup(t)
	m := newMac(t)
	s.state.addChannel(channelID, "sandbox", m.hex(), s.topic)
	aps := liveAPS()
	b := map[string]any{"channel": channelID, "env": "sandbox", "kind": "liveactivity", "aps": aps, "priority": 10, "expiration": 1700000000}
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusOK {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	r := fake.reqs[0]
	if r.URL.Path != "/4/broadcasts/apps/com.relsett.mau" {
		t.Errorf("path %s", r.URL.Path)
	}
	for h, want := range map[string]string{
		"apns-channel-id": channelID, "apns-push-type": "liveactivity", "apns-priority": "10", "apns-expiration": "1700000000", "apns-topic": "",
	} {
		if got := r.Header.Get(h); got != want {
			t.Errorf("%s = %q, want %q", h, got, want)
		}
	}
	for _, bad := range []map[string]any{
		{"channel": "a b", "env": "sandbox", "kind": "liveactivity", "aps": aps},
		{"channel": "abc", "env": "sandbox", "aps": aps, "title": "x", "data": map[string]any{"e": sealedPart}},
		{"channel": "abc", "token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": aps},
	} {
		if w := postAs(s, m, sendPath, bad); w.Code != http.StatusBadRequest {
			t.Errorf("%v: %d", bad, w.Code)
		}
	}
}

// A start may subscribe only to a channel its Mac may use; to anyone else's, it goes out without.
func TestStartSubscribesToOwnChannelsOnly(t *testing.T) {
	s, fake, _ := setup(t)
	channelRoutes(fake)
	owner, other := newMac(t), newMac(t)
	other.ip = "198.51.100.70"
	id := decode[result](t, postAs(s, owner, channelPath, map[string]any{"env": "sandbox"}).Body.Bytes()).Channel
	start := liveAPS()
	start["event"], start["input-push-channel"] = "start", id
	if w := postAs(s, other, sendPath, map[string]any{"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": start}); w.Code != http.StatusOK {
		t.Fatalf("start: %d", w.Code)
	}
	if got := decode[map[string]map[string]any](t, fake.bodies[len(fake.bodies)-1]); got["aps"]["input-push-channel"] != nil {
		t.Errorf("subscribed to another Mac's channel: %v", got["aps"])
	}
	if w := postAs(s, owner, sendPath, map[string]any{"token": deviceToken, "env": "sandbox", "kind": "liveactivity", "aps": start}); w.Code != http.StatusOK {
		t.Fatalf("start: %d", w.Code)
	}
	if got := decode[map[string]map[string]any](t, fake.bodies[len(fake.bodies)-1]); got["aps"]["input-push-channel"] != id {
		t.Errorf("own channel dropped: %v", got["aps"])
	}
}

// Channels unused for a month are deleted, those made before we kept track included; state
// outlives a restart.
func TestGarbageCollection(t *testing.T) {
	s, fake, _ := setup(t)
	path := filepath.Join(t.TempDir(), "state.json")
	st, err := loadState(path)
	if err != nil {
		t.Fatal(err)
	}
	s.state = st
	deleted := channelRoutes(fake, "b2xkLW9uZQ==")
	m := newMac(t)
	t0 := time.Unix(1_800_000_000, 0)
	now = func() time.Time { return t0 }
	fresh := decode[result](t, postAs(s, m, channelPath, map[string]any{"env": "sandbox"}).Body.Bytes()).Channel
	s.gc(t.Context(), true)
	if _, ok := s.state.owner("b2xkLW9uZQ=="); !ok {
		t.Fatal("an old channel at Apple not noted")
	}
	// A month on, the Mac used its channel yesterday; the old one nobody used.
	now = func() time.Time { return t0.Add(channelIdle - 24*time.Hour) }
	postAs(s, m, sendPath, map[string]any{"channel": fresh, "env": "sandbox", "kind": "liveactivity", "aps": liveAPS()})
	now = func() time.Time { return t0.Add(channelIdle + time.Hour) }
	s.gc(t.Context(), false)
	if len(*deleted) != 1 || (*deleted)[0] != "b2xkLW9uZQ==" {
		t.Errorf("deleted %v: want only the old one", *deleted)
	}
	if _, ok := s.state.owner(fresh); !ok {
		t.Error("a channel in use deleted")
	}
	s.state.save()
	again, err := loadState(path)
	if err != nil {
		t.Fatal(err)
	}
	if owner, _ := again.owner(fresh); owner != m.hex() || !again.knownMac(m.hex()) {
		t.Errorf("not kept across a restart: %q", owner)
	}
	// A Mac gone for half a year is forgotten.
	now = func() time.Time { return t0.Add(channelIdle + macIdle) }
	s.gc(t.Context(), false)
	if s.state.knownMac(m.hex()) {
		t.Error("an idle Mac kept")
	}
}

// Channels made for the app under its old bundle ID can be neither used nor deleted under the
// new one: they are forgotten when the server starts.
func TestChannelsOfAnotherAppAreForgotten(t *testing.T) {
	st := newStore("")
	st.addChannel("Y2hhbm5lbA==", "production", "mac", "com.relsett.mau")
	st.data.Channels["b2xk"] = &channelInfo{Env: "production", Mac: "mac"} // from before we noted the app
	st.data.Channels["b3RoZXI="] = &channelInfo{Env: "production", Mac: "mac", Topic: "com.example.other"}
	if n := st.forgetOtherApps("com.relsett.mau"); n != 2 {
		t.Fatalf("forgot %d", n)
	}
	if _, ok := st.owner("Y2hhbm5lbA=="); !ok {
		t.Fatal("this app's channel went")
	}
}

// A request the limits turn away changes nothing: an old channel stays unclaimed.
func TestRefusedBroadcastNotesNothing(t *testing.T) {
	s, _, _ := setup(t)
	t0 := time.Unix(1_800_000_000, 0)
	now = func() time.Time { return t0 }
	s.state.adopt([]string{channelID}, "sandbox", s.topic)
	m := newMac(t)
	for i := range perMac {
		b := sendBody()
		b["token"] = fmt.Sprintf("%064x", i)
		postAs(s, m, sendPath, b)
	}
	b := map[string]any{"channel": channelID, "env": "sandbox", "kind": "liveactivity", "aps": liveAPS()}
	if w := postAs(s, m, sendPath, b); w.Code != http.StatusTooManyRequests {
		t.Fatalf("over the Mac's limit: %d", w.Code)
	}
	if owner, _ := s.state.owner(channelID); owner != "" || s.state.data.Channels[channelID].Used != t0.Unix() {
		t.Errorf("a refused broadcast claimed the channel (%q) or noted a use", owner)
	}
}

// A flood of signed requests from free keys is cut short before it reaches the nonce store,
// and a full store makes room instead of turning everyone away.
func TestNonceFlood(t *testing.T) {
	s, _, _ := setup(t)
	t0 := time.Unix(1_800_000_000, 0)
	now = func() time.Time { return t0 }
	// The license path counts no new Macs: the per-key and per-address limits hold there too.
	m := newMac(t)
	for i := range authPerKey {
		if w := postAs(s, m, licensePath, map[string]any{}); w.Code == http.StatusTooManyRequests && i < licenseRequestsHour {
			t.Fatalf("request %d: 429", i)
		}
	}
	if w := postAs(s, m, licensePath, map[string]any{}); w.Code != http.StatusTooManyRequests {
		t.Fatalf("past the key's limit: %d", w.Code)
	}
	for range authPerIP - authPerKey {
		postAs(s, newMac(t), licensePath, map[string]any{})
	}
	if w := postAs(s, newMac(t), licensePath, map[string]any{}); w.Code != http.StatusTooManyRequests {
		t.Fatalf("past the address's limit: %d", w.Code)
	}
	if n := len(s.state.nonces.exp); n != authPerIP {
		t.Errorf("%d nonces kept, want %d", n, authPerIP)
	}

	// One key holds at most maxNoncesPerKey.
	st := newStore("")
	until := t0.Add(clockSkew)
	for i := range maxNoncesPerKey {
		st.useNonce("k", fmt.Sprint(i), until)
	}
	if r := st.useNonce("k", "more", until); r != nonceKeyFull {
		t.Fatalf("past the key's nonces: %v", r)
	}
	// Full: the nonce that leaves the window first makes way.
	st.useNonce("early", "x", t0.Add(time.Minute))
	for i := 0; len(st.nonces.exp) < maxNonces; i++ {
		st.useNonce(fmt.Sprint("key", i/maxNoncesPerKey), fmt.Sprint(i), until)
	}
	if r := st.useNonce("late", "x", until); r != nonceNew || len(st.nonces.exp) != maxNonces {
		t.Fatalf("a full store: %v, %d kept", r, len(st.nonces.exp))
	}
	if st.useNonce("late", "x", until) != nonceSeen || st.nonces.exp["early|x"] != 0 {
		t.Fatal("not the oldest made way")
	}
	// Past their window, they go.
	now = func() time.Time { return until.Add(time.Second) }
	if st.useNonce("k", "more", until.Add(clockSkew)) != nonceNew || len(st.nonces.exp) != 1 || len(st.nonces.perKey) != 1 {
		t.Fatalf("expired ones kept: %d", len(st.nonces.exp))
	}
}

// Nonces live in memory: a request dated before the server started may be a replay.
func TestRequestsFromBeforeStart(t *testing.T) {
	s, _, _ := setup(t)
	t0 := time.Unix(1_800_000_000, 0)
	s.started = t0
	m := newMac(t)
	send := func(at time.Time) *httptest.ResponseRecorder {
		r, b := request(sendPath, sendBody())
		r.Header.Set("X-Forwarded-For", m.ip)
		m.sign(r, b, at)
		return do(s, r)
	}
	now = func() time.Time { return t0.Add(time.Minute) }
	if w := send(t0.Add(-time.Second)); w.Code != http.StatusUnauthorized || !strings.Contains(w.Body.String(), "StaleTime") {
		t.Fatalf("dated before the start: %d %s", w.Code, w.Body)
	}
	// A Mac whose clock is a few minutes behind gets through once the server has run as long.
	now = func() time.Time { return t0.Add(10 * time.Minute) }
	if w := send(t0.Add(6 * time.Minute)); w.Code != http.StatusOK {
		t.Fatalf("a slow clock after the start: %d %s", w.Code, w.Body)
	}
	if w := send(t0.Add(14 * time.Minute)); w.Code != http.StatusOK {
		t.Fatalf("a fast clock: %d %s", w.Code, w.Body)
	}
}

// IPv6: each /48 has a budget of its own too, so one tunnel broker's /48 cannot take every new
// Mac or channel.
func TestIPv6Slash48(t *testing.T) {
	s, fake, _ := setup(t)
	channelRoutes(fake)
	if got := widerNet("2001:db8:1:2::/64"); got != "2001:db8:1::/48" {
		t.Errorf("widerNet %q", got)
	}
	if widerNet("203.0.113.5") != "" {
		t.Error("an IPv4 address has a /48")
	}
	t0 := time.Unix(1_800_000_000, 0) // an hour's start: the hourly limits hold all through
	now = func() time.Time { return t0 }
	n := 0
	v6 := func() *mac {
		n++
		m := newMac(t)
		m.ip = fmt.Sprintf("2001:db8:1:%x::1", n)
		return m
	}
	send := func(m *mac) int {
		b := sendBody()
		b["token"] = fmt.Sprintf("%064x", n)
		return postAs(s, m, sendPath, b).Code
	}
	for i := range newMacsPerIPDay * wideFactor {
		if c := send(v6()); c != http.StatusOK {
			t.Fatalf("new mac %d in its own /64: %d", i, c)
		}
	}
	if c := send(v6()); c != http.StatusTooManyRequests {
		t.Fatalf("one more new mac in the /48: %d", c)
	}
	other := newMac(t)
	other.ip = "2001:db8:2::1"
	if c := send(other); c != http.StatusOK {
		t.Fatalf("a new mac in another /48: %d", c)
	}
	// Channels: the /48's hourly budget, spread over its /64s and Macs.
	s2, fake2, _ := setup(t)
	channelRoutes(fake2)
	made := 0
	for range channelsPerIPHour * wideFactor / channelsPerMacHour * 2 {
		m := v6()
		s2.state.sawMac(m.hex())
		for range channelsPerMacHour {
			if postAs(s2, m, channelPath, map[string]any{"env": "sandbox"}).Code == http.StatusOK {
				made++
			}
			now = func() time.Time { return t0.Add(time.Duration(made/channelsMinute) * time.Minute) }
		}
	}
	if made != channelsPerIPHour*wideFactor {
		t.Errorf("%d channels from one /48, want %d", made, channelsPerIPHour*wideFactor)
	}
}

// Only what the host puts into a Live Activity's aps goes through.
func TestLiveAPSAllowlist(t *testing.T) {
	start := liveAPS()
	start["event"], start["attributes-type"], start["attributes"] = "start", "MauAttributes", map[string]any{}
	start["alert"], start["stale-date"], start["input-push-channel"] = map[string]any{"title": "Mau", "body": "Working"}, 2, channelID
	end := liveAPS()
	end["event"], end["dismissal-date"] = "end", 3
	for _, ok := range []map[string]any{start, end, liveAPS()} {
		if _, good := cleanLiveAPS(json.RawMessage(mustJSON(ok))); !good {
			t.Errorf("refused %s", mustJSON(ok))
		}
	}
	row := func(k string, v any) map[string]any {
		a := liveAPS()
		a["content-state"].(map[string]any)["rows"].([]any)[0].(map[string]any)[k] = v
		return a
	}
	top := func(k string, v any) map[string]any {
		a := liveAPS()
		a[k] = v
		return a
	}
	cs := liveAPS()
	cs["content-state"].(map[string]any)["note"] = "hi"
	usage := liveAPS()
	usage["content-state"].(map[string]any)["usage"].([]any)[0].(map[string]any)["used"] = "lots"
	for name, bad := range map[string]map[string]any{
		"row key":         row("note", "Call 555"),
		"status":          row("status", "Your bank says hi"),
		"id not a string": row("id", 5),
		"since":           row("since", "yesterday"),
		"aps key":         top("sound", "default"),
		"event":           top("event", "hello"),
		"attributes":      top("attributes", map[string]any{"name": "Bank"}),
		"attributes-type": top("attributes-type", "Other"),
		"timestamp":       top("timestamp", "now"),
		"channel":         top("input-push-channel", "a b"),
		"content-state":   cs,
		"usage used":      usage,
		"null timestamp":  top("timestamp", nil),
		"rows not a list": top("content-state", map[string]any{"rows": "x"}),
		"content not obj": top("content-state", "x"),
	} {
		if _, good := cleanLiveAPS(json.RawMessage(mustJSON(bad))); good {
			t.Errorf("%s: let through", name)
		}
	}
	for _, id := range []string{"tmux:%12", "herdr:w3:pH"} {
		if out, good := cleanLiveAPS(json.RawMessage(mustJSON(row("id", id)))); !good || !strings.Contains(string(out), id) {
			t.Errorf("session %q refused or changed: %s", id, out)
		}
	}
	// An id of another shape goes out as a digest: the row keeps its identity, the text goes.
	for _, id := range []string{"Call us now at 555 0100", strings.Repeat("a", 65)} {
		out, good := cleanLiveAPS(json.RawMessage(mustJSON(row("id", id))))
		if !good || strings.Contains(string(out), id) || !strings.Contains(string(out), `"id":"x:`) {
			t.Errorf("id %q: %v %s", id, good, out)
		}
	}
	if _, good := cleanLiveAPS(json.RawMessage(mustJSON(row("since", nil)))); !good {
		t.Error("a NaN (null) number refused")
	}
}

// state.json is written from a copy: what changes meanwhile is in the next save.
func TestSaveWritesASnapshot(t *testing.T) {
	path := filepath.Join(t.TempDir(), "state.json")
	st, err := loadState(path)
	if err != nil {
		t.Fatal(err)
	}
	st.sawMac("m1")
	st.addChannel("Y2g=", "sandbox", "m1", "com.relsett.mau")
	st.mu.Lock()
	snap := st.snapshotLocked()
	st.mu.Unlock()
	st.dropChannel("Y2g=")
	if snap.Channels["Y2g="] == nil || snap.Macs["m1"] == nil {
		t.Fatal("the snapshot changed with the store")
	}
	st.save()
	again, err := loadState(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := again.owner("Y2g="); ok || !again.knownMac("m1") {
		t.Fatal("the saved state is not the store's")
	}
	if again.count("m1", "sandbox") != 0 {
		t.Fatal("the index of a dropped channel kept")
	}
}

// A replayed request is turned away before it counts: replays of a captured request cannot
// use up its Mac's budget.
func TestReplaysDoNotUseTheBudget(t *testing.T) {
	s, _, _ := setup(t)
	m := newMac(t)
	r, b := request(sendPath, sendBody())
	m.sign(r, b, now())
	if w := do(s, r); w.Code != http.StatusOK {
		t.Fatalf("first: %d", w.Code)
	}
	for range authPerKey + 5 {
		again := httptest.NewRequest(http.MethodPost, sendPath, strings.NewReader(string(b)))
		again.Header = r.Header.Clone()
		again.Header.Set("X-Forwarded-For", "203.0.113.66")
		if w := do(s, again); w.Code != http.StatusUnauthorized || !strings.Contains(w.Body.String(), "Replay") {
			t.Fatalf("replay: %d %s", w.Code, w.Body)
		}
	}
	b2 := sendBody()
	b2["token"] = strings.Repeat("d", 64)
	if w := postAs(s, m, sendPath, b2); w.Code != http.StatusOK {
		t.Fatalf("the Mac after replays: %d %s", w.Code, w.Body)
	}
}

func TestTheRelayListIsHandedOutAsItIs(t *testing.T) {
	s, _, _ := setup(t)
	get := func(method string) *httptest.ResponseRecorder {
		return do(s, httptest.NewRequest(method, relaysPath, nil))
	}
	// None yet.
	if w := get(http.MethodGet); w.Code != http.StatusNotFound {
		t.Fatalf("no file: got %d", w.Code)
	}
	s.relaysFile = filepath.Join(t.TempDir(), "relays.json")
	if w := get(http.MethodGet); w.Code != http.StatusNotFound {
		t.Fatalf("missing file: got %d", w.Code)
	}
	doc := `{"list":"{\"issued\":1,\"relays\":[]}","sig":"00"}`
	if err := os.WriteFile(s.relaysFile, []byte(doc), 0o644); err != nil {
		t.Fatal(err)
	}
	w := get(http.MethodGet)
	if w.Code != http.StatusOK || w.Body.String() != doc || w.Header().Get("Content-Type") != "application/json" {
		t.Fatalf("got %d %q", w.Code, w.Body.String())
	}
	// No one sends anything here, and nothing too big is handed out.
	if w := get(http.MethodPost); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST: got %d", w.Code)
	}
	if err := os.WriteFile(s.relaysFile, []byte(strings.Repeat("x", maxRelaysFile+1)), 0o644); err != nil {
		t.Fatal(err)
	}
	if w := get(http.MethodGet); w.Code != http.StatusNotFound {
		t.Fatalf("too big: got %d", w.Code)
	}
}
