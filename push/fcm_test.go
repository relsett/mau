package main

import (
	"crypto"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

// An FCM registration token's shape: an instance id, a colon, then base64url.
var fcmToken = "dQw4w9WgXcQ:APA91b" + strings.Repeat("Hk-_9z", 24)

// fakeFCM is Google's OAuth token endpoint and FCM's send endpoint in one server.
type fakeFCM struct {
	mu        sync.Mutex
	exchanges []url.Values
	sends     [][]byte
	auths     []string
	// What a send gets: status and body, in turn (the last one repeats); 200 when empty.
	answers []fakeAnswer
	access  int // access tokens handed out
}

type fakeAnswer struct {
	status int
	body   string
}

func (f *fakeFCM) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	b, _ := io.ReadAll(r.Body)
	f.mu.Lock()
	defer f.mu.Unlock()
	switch {
	case r.URL.Path == "/token":
		form, _ := url.ParseQuery(string(b))
		f.exchanges = append(f.exchanges, form)
		f.access++
		w.Header().Set("Content-Type", "application/json")
		io.WriteString(w, `{"access_token":"ya29.access-`+string(rune('0'+f.access))+`","expires_in":3599,"token_type":"Bearer"}`)
	case r.URL.Path == "/v1/projects/mau-test/messages:send":
		f.sends, f.auths = append(f.sends, b), append(f.auths, r.Header.Get("Authorization"))
		a := fakeAnswer{status: http.StatusOK, body: `{"name":"projects/mau-test/messages/0:1"}`}
		if len(f.answers) > 0 {
			a = f.answers[0]
			if len(f.answers) > 1 {
				f.answers = f.answers[1:]
			}
		}
		w.WriteHeader(a.status)
		io.WriteString(w, a.body)
	default:
		w.WriteHeader(http.StatusNotFound)
	}
}

// serviceAccountJSON is a key file as the Firebase console hands it out.
func serviceAccountJSON(t *testing.T, key *rsa.PrivateKey, tokenURI string) []byte {
	t.Helper()
	der, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		t.Fatal(err)
	}
	b, _ := json.Marshal(map[string]string{
		"type": "service_account", "project_id": "mau-test", "private_key_id": "kid123",
		"private_key":  string(pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der})),
		"client_email": "push@mau-test.iam.gserviceaccount.com", "client_id": "1",
		"token_uri": tokenURI,
	})
	return b
}

func setupFCM(t *testing.T) (*server, *fakeFCM, *rsa.PrivateKey) {
	t.Helper()
	s, _, _ := setup(t)
	fake := &fakeFCM{}
	ts := httptest.NewTLSServer(fake)
	t.Cleanup(ts.Close)
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	f, err := parseFCM(serviceAccountJSON(t, key, ts.URL+"/token"), ts.Client())
	if err != nil {
		t.Fatal(err)
	}
	f.base = ts.URL
	s.fcm = f
	return s, fake, key
}

func fcmBody() map[string]any {
	b := sendBody()
	b["token"], b["env"] = fcmToken, "fcm"
	return b
}

func TestFCMSend(t *testing.T) {
	s, fake, key := setupFCM(t)
	w := postAs(s, newMac(t), sendPath, fcmBody())
	if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"ok":true}` {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	if len(fake.exchanges) != 1 || len(fake.sends) != 1 {
		t.Fatalf("%d token exchanges, %d sends", len(fake.exchanges), len(fake.sends))
	}

	// The access token is asked for with a JWT the service account signed (RFC 7523).
	form := fake.exchanges[0]
	if form.Get("grant_type") != "urn:ietf:params:oauth:grant-type:jwt-bearer" {
		t.Errorf("grant_type %q", form.Get("grant_type"))
	}
	parts := strings.Split(form.Get("assertion"), ".")
	if len(parts) != 3 {
		t.Fatalf("assertion has %d parts", len(parts))
	}
	enc := base64.RawURLEncoding
	hb, _ := enc.DecodeString(parts[0])
	cb, _ := enc.DecodeString(parts[1])
	if hdr := decode[map[string]any](t, hb); hdr["alg"] != "RS256" || hdr["kid"] != "kid123" {
		t.Errorf("jwt header %v", hdr)
	}
	cl := decode[map[string]any](t, cb)
	iat, _ := cl["iat"].(float64)
	exp, _ := cl["exp"].(float64)
	if cl["iss"] != "push@mau-test.iam.gserviceaccount.com" || cl["scope"] != fcmScope || !strings.HasSuffix(cl["aud"].(string), "/token") ||
		exp-iat != 3600 || time.Since(time.Unix(int64(iat), 0)).Abs() > time.Minute {
		t.Errorf("jwt claims %v", cl)
	}
	sig, _ := enc.DecodeString(parts[2])
	sum := sha256.Sum256([]byte(parts[0] + "." + parts[1]))
	if err := rsa.VerifyPKCS1v15(&key.PublicKey, crypto.SHA256, sum[:], sig); err != nil {
		t.Errorf("jwt signature: %v", err)
	}

	if fake.auths[0] != "Bearer ya29.access-1" {
		t.Errorf("authorization %q", fake.auths[0])
	}
	// Only the sealed part goes to Google: no title, text, category, session or thread.
	want := map[string]any{"message": map[string]any{
		"token":   fcmToken,
		"data":    map[string]any{"e": sealedPart},
		"android": map[string]any{"priority": "high"},
	}}
	if g, w := mustJSON(decode[map[string]any](t, fake.sends[0])), mustJSON(want); g != w {
		t.Errorf("message\n got %s\nwant %s", g, w)
	}
}

func TestFCMAccessTokenCachedUntilItExpires(t *testing.T) {
	s, fake, _ := setupFCM(t)
	m := newMac(t)
	t0 := time.Now()
	now = func() time.Time { return t0 }
	postAs(s, m, sendPath, fcmBody())
	now = func() time.Time { return t0.Add(50 * time.Minute) }
	postAs(s, m, sendPath, fcmBody())
	if len(fake.exchanges) != 1 || fake.auths[0] != fake.auths[1] {
		t.Fatalf("%d exchanges, %v: the access token is used while it lasts", len(fake.exchanges), fake.auths)
	}
	// 3599 s, less the margin: a new one at 55 minutes.
	now = func() time.Time { return t0.Add(55 * time.Minute) }
	postAs(s, m, sendPath, fcmBody())
	if len(fake.exchanges) != 2 || fake.auths[2] != "Bearer ya29.access-2" {
		t.Fatalf("%d exchanges, %v: a new access token before the old one expires", len(fake.exchanges), fake.auths)
	}
}

// Google no longer takes the access token in hand: a new one, and the message goes once more.
func TestFCMRefusedAccessTokenIsRenewed(t *testing.T) {
	s, fake, _ := setupFCM(t)
	fake.answers = []fakeAnswer{{http.StatusUnauthorized, `{"error":{"code":401,"status":"UNAUTHENTICATED"}}`}, {http.StatusOK, `{}`}}
	if w := postAs(s, newMac(t), sendPath, fcmBody()); w.Code != http.StatusOK {
		t.Fatalf("got %d %s", w.Code, w.Body)
	}
	if len(fake.exchanges) != 2 || fake.auths[1] != "Bearer ya29.access-2" {
		t.Errorf("%d exchanges, %v", len(fake.exchanges), fake.auths)
	}
}

// A token that will never work again comes back as 410, as APNs' Unregistered does, so the Mac
// drops it; other failures do not. None says "BadDeviceToken" (the Mac would try the token at
// Apple).
func TestFCMGoneTokens(t *testing.T) {
	fcmErr := func(code int, status, details string) string {
		return fmt.Sprintf(`{"error":{"code":%d,"status":%q,"details":[%s]}}`, code, status, details)
	}
	cases := []struct {
		name   string
		answer fakeAnswer
		code   int
		reason string
	}{
		{"unregistered", fakeAnswer{404, fcmErr(404, "NOT_FOUND", `{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"UNREGISTERED"}`)}, 410, "UNREGISTERED"},
		{"another project", fakeAnswer{403, fcmErr(403, "PERMISSION_DENIED", `{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"SENDER_ID_MISMATCH"}`)}, 410, "SENDER_ID_MISMATCH"},
		{"bad token", fakeAnswer{400, fcmErr(400, "INVALID_ARGUMENT", `{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"INVALID_ARGUMENT"},{"@type":"type.googleapis.com/google.rpc.BadRequest","fieldViolations":[{"field":"message.token","description":"Invalid registration token"}]}`)}, 410, "INVALID_TOKEN"},
		{"bad token, no field named", fakeAnswer{400, `{"error":{"code":400,"message":"The registration token is not a valid FCM registration token","status":"INVALID_ARGUMENT","details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"INVALID_ARGUMENT"}]}}`}, 410, "INVALID_TOKEN"},
		{"bad payload", fakeAnswer{400, fcmErr(400, "INVALID_ARGUMENT", `{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"INVALID_ARGUMENT"},{"@type":"type.googleapis.com/google.rpc.BadRequest","fieldViolations":[{"field":"message.data"}]}`)}, 502, "INVALID_ARGUMENT"},
		{"quota", fakeAnswer{429, fcmErr(429, "RESOURCE_EXHAUSTED", `{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"QUOTA_EXCEEDED"}`)}, 502, "QUOTA_EXCEEDED"},
		{"no such project", fakeAnswer{404, `{"error":{"code":404,"status":"NOT_FOUND"}}`}, 502, "NOT_FOUND"},
		{"unavailable", fakeAnswer{503, `oops`}, 502, ""},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			s, fake, _ := setupFCM(t)
			fake.answers = []fakeAnswer{c.answer}
			w := postAs(s, newMac(t), sendPath, fcmBody())
			got := decode[result](t, w.Body.Bytes())
			if w.Code != c.code || got.Reason != c.reason {
				t.Errorf("got %d %+v, want %d %q", w.Code, got, c.code, c.reason)
			}
			if strings.Contains(w.Body.String(), "BadDeviceToken") {
				t.Errorf("reply %s", w.Body)
			}
		})
	}
}

func TestFCMRefusals(t *testing.T) {
	// Without a service account, "fcm" is no environment here.
	s, _, _ := setup(t)
	if w := postAs(s, newMac(t), sendPath, fcmBody()); w.Code != http.StatusBadRequest || decode[result](t, w.Body.Bytes()).Reason != "BadEnv" {
		t.Errorf("unconfigured: %d %s", w.Code, w.Body)
	}

	s, fake, _ := setupFCM(t)
	m := newMac(t)
	refused := func(name, reason string, body map[string]any, path string) {
		t.Helper()
		w := postAs(s, m, path, body)
		if w.Code != http.StatusBadRequest || decode[result](t, w.Body.Bytes()).Reason != reason {
			t.Errorf("%s: %d %s, want %s", name, w.Code, w.Body, reason)
		}
	}
	b := fcmBody()
	b["token"] = deviceToken + "/../x"
	refused("token with a slash", "BadToken", b, sendPath)
	b["token"] = "short"
	refused("short token", "BadToken", b, sendPath)
	b = fcmBody()
	b["data"] = map[string]any{}
	refused("unsealed", "Unsealed", b, sendPath)
	b = fcmBody()
	b["kind"], b["aps"] = "liveactivity", liveAPS()
	refused("live activity", "BadKind", b, sendPath)
	b = fcmBody()
	delete(b, "token")
	b["kind"], b["channel"] = "liveactivity", channelID
	refused("broadcast", "BadKind", b, sendPath)
	refused("channel", "BadEnv", map[string]any{"env": "fcm"}, channelPath)
	refused("channel delete", "BadEnv", map[string]any{"env": "fcm", "channel": channelID}, channelDeletePath)
	if len(fake.sends) != 0 || len(fake.exchanges) != 0 {
		t.Errorf("Google was asked %d/%d times", len(fake.sends), len(fake.exchanges))
	}
}

// FCM tokens count against the same per-device budget as APNs ones.
func TestFCMRateLimitPerDevice(t *testing.T) {
	s, fake, _ := setupFCM(t)
	m := newMac(t)
	t0 := time.Unix(1_800_000_000, 0) // start of a minute
	now = func() time.Time { return t0 }
	for i := range perTarget + 1 {
		w := postAs(s, m, sendPath, fcmBody())
		if want := map[bool]int{true: http.StatusTooManyRequests, false: http.StatusOK}[i == perTarget]; w.Code != want {
			t.Fatalf("send %d: %d", i, w.Code)
		}
	}
	if len(fake.sends) != perTarget {
		t.Errorf("FCM got %d", len(fake.sends))
	}
}

// A key it cannot use leaves Android without alerts and the iPhones with theirs.
func TestABadFCMKeyKeepsAPNs(t *testing.T) {
	dir := t.TempDir()
	key, _ := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	der, _ := x509.MarshalPKCS8PrivateKey(key)
	os.WriteFile(filepath.Join(dir, "apns.p8"), pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der}), 0o600)
	os.WriteFile(filepath.Join(dir, "fcm.json"), []byte(`{"type":"service_account","project_id":"p","client_email":"e","private_key":"broken"}`), 0o600)
	for k, v := range map[string]string{"MAU_PUSH_TOKEN": secret, "MAU_APNS_KEY_ID": "KEYID12345", "MAU_APNS_KEY_FILE": filepath.Join(dir, "apns.p8"),
		"MAU_PUSH_STATE": dir, "MAU_FCM_KEY_FILE": filepath.Join(dir, "fcm.json")} {
		t.Setenv(k, v)
	}
	s, err := fromEnv()
	if err != nil || s.fcm != nil {
		t.Fatalf("fromEnv: %v, fcm %v", err, s != nil && s.fcm != nil)
	}
}

func TestParseFCMKey(t *testing.T) {
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	if f, err := parseFCM(serviceAccountJSON(t, key, ""), nil); err != nil || f.tokenURL != "https://oauth2.googleapis.com/token" || f.project != "mau-test" {
		t.Errorf("default token_uri: %v %+v", err, f)
	}
	if _, err := parseFCM(serviceAccountJSON(t, key, "http://evil.example/token"), nil); err == nil {
		t.Error("an http token_uri was taken")
	}
	var m map[string]string
	json.Unmarshal(serviceAccountJSON(t, key, ""), &m)
	m["type"] = "authorized_user"
	b, _ := json.Marshal(m)
	if _, err := parseFCM(b, nil); err == nil {
		t.Error("a user's credentials were taken")
	}
	m["type"], m["private_key"] = "service_account", "not a key"
	b, _ = json.Marshal(m)
	if _, err := parseFCM(b, nil); err == nil {
		t.Error("a key without PEM was taken")
	}
	if _, err := parseFCM([]byte("{"), nil); err == nil {
		t.Error("broken JSON was taken")
	}
}
