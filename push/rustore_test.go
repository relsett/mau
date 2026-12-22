package main

import (
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha512"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"
)

// fakeRuStore answers as RuStore's public API: a token for a request signed with the key, and
// the invoices it holds (sandbox ones apart) for that token.
type fakeRuStore struct {
	t   *testing.T
	pub *rsa.PublicKey

	mu       sync.Mutex
	invoices map[string]map[string]any // "<sandbox>/<id>" → body
	auths    int
	asks     int
	down     bool
	bare404  bool
	// The token it hands out, and whether it takes it (false: it ended early).
	token      string
	tokenTaken bool
}

const fakeInvoicePurchase = "38746279-3eae-4a41-b10c-f0bd7b36042b"

func newFakeRuStore(t *testing.T) (*fakeRuStore, *rustoreClient) {
	t.Helper()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	der, _ := x509.MarshalPKCS8PrivateKey(key)
	file, _ := json.Marshal(rustoreKeyFile{KeyID: "1275328", PrivateKey: base64.StdEncoding.EncodeToString(der)})
	f := &fakeRuStore{t: t, pub: &key.PublicKey, invoices: map[string]map[string]any{}, token: "jwe-1", tokenTaken: true}
	ts := httptest.NewServer(f)
	t.Cleanup(ts.Close)
	c, err := parseRuStore(file, defaultRuStoreApp, ts.Client())
	if err != nil {
		t.Fatal(err)
	}
	c.base = ts.URL
	return f, c
}

func invoice(id, status string) map[string]any {
	return map[string]any{
		"invoiceId": json.Number(id), "invoiceDate": "2026-12-20T14:31:33+03:00", "invoiceStatus": status,
		"appId": json.Number(defaultRuStoreApp), "ownerCode": 67890, "purchaseId": fakeInvoicePurchase,
		"paymentInfo":          map[string]any{"paymentDate": "2026-12-20T14:32:00+03:00", "paymentWayCode": "SBP"},
		"order":                map[string]any{"orderId": "o-1", "itemCode": defaultProduct, "amountCurrent": 100000, "currency": "RUB"},
		"acknowledgementState": "PENDING",
	}
}

func (f *fakeRuStore) put(id string, sandbox bool, body map[string]any) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.invoices[map[bool]string{true: "s", false: "p"}[sandbox]+"/"+id] = body
}

func (f *fakeRuStore) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	answer := func(code int, c string, body any) {
		w.WriteHeader(code)
		json.NewEncoder(w).Encode(map[string]any{"code": c, "message": nil, "body": body, "timestamp": "2026-12-21T10:00:00+03:00"})
	}
	if f.down {
		w.WriteHeader(http.StatusBadGateway)
		return
	}
	if f.bare404 && r.Method == http.MethodGet {
		w.WriteHeader(http.StatusNotFound)
		w.Write([]byte("<html>Not Found</html>"))
		return
	}
	if r.URL.Path == "/public/auth/" && r.Method == http.MethodPost {
		var req struct{ KeyID, Timestamp, Signature string }
		json.NewDecoder(r.Body).Decode(&req)
		sig, _ := base64.StdEncoding.DecodeString(req.Signature)
		sum := sha512.Sum512([]byte(req.KeyID + req.Timestamp))
		if req.KeyID != "1275328" || rsa.VerifyPKCS1v15(f.pub, crypto.SHA512, sum[:], sig) != nil {
			answer(http.StatusBadRequest, "ERROR", nil)
			return
		}
		if _, err := time.Parse("2006-01-02T15:04:05.000-07:00", req.Timestamp); err != nil {
			f.t.Errorf("timestamp %q: %v", req.Timestamp, err)
		}
		f.auths++
		f.tokenTaken = true
		answer(http.StatusOK, "OK", map[string]any{"jwe": f.token, "ttl": 900})
		return
	}
	if r.Method != http.MethodGet || r.Header.Get("Public-Token") != f.token || !f.tokenTaken {
		answer(http.StatusUnauthorized, "ERROR", nil)
		return
	}
	var where string
	switch {
	case strings.HasPrefix(r.URL.Path, "/public/v2/invoices/"):
		where = "p/" + strings.TrimPrefix(r.URL.Path, "/public/v2/invoices/")
	case strings.HasPrefix(r.URL.Path, "/public/sandbox/v2/invoices/"):
		where = "s/" + strings.TrimPrefix(r.URL.Path, "/public/sandbox/v2/invoices/")
	default:
		w.WriteHeader(http.StatusNotFound)
		return
	}
	f.asks++
	body, ok := f.invoices[where]
	if !ok {
		// What RuStore answers for an unknown invoice (seen live, 2026-12-22).
		answer(http.StatusNotFound, "ERROR", nil)
		return
	}
	answer(http.StatusOK, "OK", body)
}

func (f *fakeRuStore) counts() (auths, asks int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.auths, f.asks
}

func rustoreBody(invoice, purchase string, sandbox bool) map[string]any {
	return map[string]any{"rustore": map[string]any{"invoice": invoice, "purchase": purchase, "sandbox": sandbox}}
}

func TestRuStorePurchaseLicensesThePhoneAndItsHosts(t *testing.T) {
	s, _, _ := setup(t)
	f, c := newFakeRuStore(t)
	s.rustore, s.enforce = c, true
	f.put("123456789", false, invoice("123456789", "CONFIRMED"))
	phone, host := newMac(t), newMac(t)
	body := rustoreBody("123456789", strings.ToUpper(fakeInvoicePurchase), false)
	body["hosts"] = []string{host.hex()}
	w := postAs(s, phone, licensePath, body)
	if r := licenseOf(t, w); w.Code != http.StatusOK || !r.Licensed || r.Until != 0 {
		t.Fatalf("purchase: %d %s", w.Code, w.Body)
	}
	if s.state.licenseOf(host.hex()) != "rustore-123456789" {
		t.Fatal("the phone's host did not join its license")
	}
	if lic := s.state.data.Licenses["rustore-123456789"]; lic.Env != rustoreEnv || lic.Until != 0 || lic.Purchased != 1797766320 {
		t.Fatalf("kept as %+v", lic)
	}
	// Sent again within a day: taken without asking RuStore; the token is kept between asks.
	phone2 := newMac(t)
	if r := licenseOf(t, postAs(s, phone2, licensePath, rustoreBody("123456789", fakeInvoicePurchase, false))); !r.Licensed {
		t.Fatalf("second phone: %+v", r)
	}
	if auths, asks := f.counts(); auths != 1 || asks != 1 {
		t.Fatalf("RuStore asked %d times, %d tokens", asks, auths)
	}
	// Someone who knows only the invoice number gets nothing, even while it is kept.
	if w := postAs(s, newMac(t), licensePath, rustoreBody("123456789", "00000000-0000-0000-0000-000000000000", false)); w.Code != http.StatusBadRequest || licenseOf(t, w).Licensed {
		t.Fatalf("a guessed invoice: %d %s", w.Code, w.Body)
	}
	// A day later it asks again, with the token it has while it lasts, and a new one after.
	t0 := time.Now()
	now = func() time.Time { return t0.Add(rustoreRecheck + time.Minute) }
	postAs(s, phone2, licensePath, rustoreBody("123456789", fakeInvoicePurchase, false))
	if auths, asks := f.counts(); auths != 2 || asks != 3 {
		t.Fatalf("after a day: RuStore asked %d times, %d tokens", asks, auths)
	}
	// A token RuStore stops taking early is asked for again, once.
	f.mu.Lock()
	f.tokenTaken, f.token = false, "jwe-2"
	f.mu.Unlock()
	if _, err := c.invoice("123456789", false); err != nil {
		t.Fatalf("with a token that ended early: %v", err)
	}
}

func TestRuStoreRefusesWrongPurchases(t *testing.T) {
	s, _, _ := setup(t)
	f, c := newFakeRuStore(t)
	s.rustore = c
	other := invoice("2", "CONFIRMED")
	other["appId"] = json.Number("3399750")
	product := invoice("3", "CONFIRMED")
	product["order"] = map[string]any{"itemCode": "com.relsett.mau.tip"}
	f.put("2", false, other)
	f.put("3", false, product)
	f.put("4", false, invoice("4", "CANCELLED"))
	f.put("5", false, invoice("5", "REJECTED"))
	f.put("6", false, invoice("6", "REFUNDED"))
	f.put("7", true, invoice("7", "CONFIRMED"))
	f.put("8", false, invoice("8", "CONFIRMED"))
	for name, req := range map[string]map[string]any{
		"another app":         rustoreBody("2", fakeInvoicePurchase, false),
		"another product":     rustoreBody("3", fakeInvoicePurchase, false),
		"not paid":            rustoreBody("4", fakeInvoicePurchase, false),
		"rejected":            rustoreBody("5", fakeInvoicePurchase, false),
		"refunded":            rustoreBody("6", fakeInvoicePurchase, false),
		"another purchase id": rustoreBody("8", "00000000-0000-0000-0000-000000000000", false),
		"not a number":        rustoreBody("../auth", fakeInvoicePurchase, false),
		"no purchase id":      rustoreBody("8", "", false),
	} {
		w := postAs(s, newMac(t), licensePath, req)
		if r := licenseOf(t, w); w.Code != http.StatusBadRequest || r.Licensed || r.Reason != "BadTransaction" {
			t.Fatalf("%s: %d %s", name, w.Code, w.Body)
		}
	}
	if len(s.state.data.Licenses) != 0 {
		t.Fatalf("licenses kept: %v", s.state.data.Licenses)
	}
	// Not known yet, or still being paid (a sandbox one asked as real is not known either):
	// neither taken nor refused, so the phone sends it again.
	f.put("11", false, invoice("11", "PROCESSING"))
	f.put("12", false, invoice("12", "PAID"))
	for name, req := range map[string]map[string]any{
		"unknown invoice": rustoreBody("1", fakeInvoicePurchase, false),
		"sandbox as real": rustoreBody("7", fakeInvoicePurchase, false),
		"being paid":      rustoreBody("11", fakeInvoicePurchase, false),
		"held":            rustoreBody("12", fakeInvoicePurchase, false),
	} {
		w := postAs(s, newMac(t), licensePath, req)
		if r := licenseOf(t, w); w.Code != http.StatusOK || r.Licensed || r.Reason != "StoreUnreachable" {
			t.Fatalf("%s: %d %s", name, w.Code, w.Body)
		}
	}
	// A bare 404 from something in front of RuStore is no answer either.
	f.mu.Lock()
	f.bare404 = true
	f.mu.Unlock()
	if w := postAs(s, newMac(t), licensePath, rustoreBody("8", fakeInvoicePurchase, false)); w.Code != http.StatusOK || licenseOf(t, w).Reason != "StoreUnreachable" {
		t.Fatalf("bare 404: %d %s", w.Code, w.Body)
	}
}

// RuStore out of reach, or no key on this server: the purchase is neither taken nor refused,
// and the phone sends it again later.
func TestRuStoreUnreachableIsNotARefusal(t *testing.T) {
	s, _, _ := setup(t)
	phone := newMac(t)
	req := rustoreBody("9", fakeInvoicePurchase, false)
	// The rest of the request is answered all the same: where the phone stands.
	if w := postAs(s, phone, licensePath, req); w.Code != http.StatusOK || licenseOf(t, w).Reason != "StoreUnreachable" || licenseOf(t, w).Licensed {
		t.Fatalf("no key: %d %s", w.Code, w.Body)
	}
	f, c := newFakeRuStore(t)
	s.rustore = c
	f.put("9", false, invoice("9", "CONFIRMED"))
	f.mu.Lock()
	f.down = true
	f.mu.Unlock()
	if w := postAs(s, phone, licensePath, req); w.Code != http.StatusOK || licenseOf(t, w).Reason != "StoreUnreachable" {
		t.Fatalf("RuStore down: %d %s", w.Code, w.Body)
	}
	f.mu.Lock()
	f.down = false
	f.mu.Unlock()
	if w := postAs(s, phone, licensePath, req); w.Code != http.StatusOK || !licenseOf(t, w).Licensed {
		t.Fatalf("RuStore back: %d %s", w.Code, w.Body)
	}
	// One phone cannot make the server ask RuStore without end.
	asked := 0
	for i := 0; i < 2*rustoreAsksHour; i++ {
		_, before := f.counts()
		postAs(s, phone, licensePath, rustoreBody("10", fakeInvoicePurchase, false))
		if _, after := f.counts(); after > before {
			asked++
		}
	}
	if asked > rustoreAsksHour {
		t.Fatalf("asked RuStore %d times for one phone in an hour", asked)
	}
}

func TestRuStoreSandboxPurchasesLastAMonth(t *testing.T) {
	s, _, _ := setup(t)
	f, c := newFakeRuStore(t)
	s.rustore = c
	f.put("77", true, invoice("77", "CONFIRMED"))
	phone := newMac(t)
	paid := time.Date(2026, 12, 20, 11, 32, 0, 0, time.UTC)
	now = func() time.Time { return paid.Add(time.Hour) }
	if r := licenseOf(t, postAs(s, phone, licensePath, rustoreBody("77", fakeInvoicePurchase, true))); !r.Licensed || r.Until != paid.Add(sandboxLicense).Unix() {
		t.Fatalf("sandbox purchase: %+v", r)
	}
	now = func() time.Time { return paid.Add(sandboxLicense + time.Hour) }
	if s.state.licenseOf(phone.hex()) != "" {
		t.Fatal("a sandbox purchase lasted past its month")
	}
	// Sent after that, it is refused, not answered as if it were still being checked.
	if w := postAs(s, phone, licensePath, rustoreBody("77", fakeInvoicePurchase, true)); w.Code != http.StatusBadRequest {
		t.Fatalf("an ended sandbox purchase: %d %s", w.Code, w.Body)
	}
	// A real purchase with the same invoice number is a license of its own, for good.
	f.put("77", false, invoice("77", "CONFIRMED"))
	buyer := newMac(t)
	if r := licenseOf(t, postAs(s, buyer, licensePath, rustoreBody("77", fakeInvoicePurchase, false))); !r.Licensed || r.Until != 0 {
		t.Fatalf("the real purchase after a test one: %+v", r)
	}
	if s.state.licenseOf(buyer.hex()) != "rustore-77" || s.state.data.Licenses["rustore-sandbox-77"] == nil {
		t.Fatalf("licenses: %v", s.state.data.Licenses)
	}
	// The daily check asks each where it was bought.
	f.put("77", true, invoice("77", "REFUNDED"))
	if n := s.recheckRuStore(0); n != 1 || s.state.licenseOf(buyer.hex()) == "" {
		t.Fatalf("the test purchase's refund: %d ended, buyer under %q", n, s.state.licenseOf(buyer.hex()))
	}
}

func TestARuStoreRefundEndsTheLicense(t *testing.T) {
	s, _, _ := setup(t)
	f, c := newFakeRuStore(t)
	s.rustore = c
	f.put("55", false, invoice("55", "CONFIRMED"))
	f.put("56", false, invoice("56", "CONFIRMED"))
	phone, host, other := newMac(t), newMac(t), newMac(t)
	body := rustoreBody("55", fakeInvoicePurchase, false)
	body["hosts"] = []string{host.hex()}
	postAs(s, phone, licensePath, body)
	postAs(s, other, licensePath, rustoreBody("56", fakeInvoicePurchase, false))
	if s.state.licenseOf(host.hex()) == "" || s.state.licenseOf(other.hex()) == "" {
		t.Fatal("not licensed")
	}
	// Refunded: the daily check ends that license, and only that one.
	refunded := invoice("55", "REFUNDED")
	refunded["refundDate"] = "2026-12-21T10:00:00+03:00"
	f.put("55", false, refunded)
	if n := s.recheckRuStore(0); n != 1 {
		t.Fatalf("%d license(s) ended", n)
	}
	if s.state.licenseOf(phone.hex()) != "" || s.state.licenseOf(host.hex()) != "" || s.state.licenseOf(other.hex()) == "" {
		t.Fatal("the refund ended the wrong licenses")
	}
	if s.state.revoked("rustore-55") != 1797836400 {
		t.Fatalf("refunded at %d", s.state.revoked("rustore-55"))
	}
	// Sent again, it brings nothing back; sent once more, RuStore is not asked again.
	for i := 0; i < 2; i++ {
		if w := postAs(s, phone, licensePath, rustoreBody("55", fakeInvoicePurchase, false)); w.Code != http.StatusBadRequest || licenseOf(t, w).Licensed {
			t.Fatalf("the refunded purchase again: %d %s", w.Code, w.Body)
		}
	}
	_, asks := f.counts()
	if _, again := f.counts(); again != asks {
		t.Fatal("RuStore asked about a refund it told of already")
	}
	// Sent by a phone while being refunded: it ends then too (REVERSED would as well).
	f.put("56", false, invoice("56", "REFUNDING"))
	c.noteChecked("rustore-56", "", false)
	if w := postAs(s, other, licensePath, rustoreBody("56", fakeInvoicePurchase, false)); w.Code != http.StatusBadRequest || s.state.licenseOf(other.hex()) != "" {
		t.Fatalf("refunding: %d %s", w.Code, w.Body)
	}
	// A refund that did not go through: RuStore says paid again, and once its word on the
	// refund is a day old, it licenses again.
	f.put("56", false, invoice("56", "CONFIRMED"))
	t0 := time.Now()
	now = func() time.Time { return t0.Add(rustoreRecheck + time.Minute) }
	if w := postAs(s, other, licensePath, rustoreBody("56", fakeInvoicePurchase, false)); w.Code != http.StatusOK || !licenseOf(t, w).Licensed {
		t.Fatalf("after the refund failed: %d %s", w.Code, w.Body)
	}
}

// An old phone's request, without "rustore", is answered as before; a server from before reads
// a new phone's as a plain question (json ignores the field it does not know).
func TestRuStoreFieldIsOptional(t *testing.T) {
	var req licenseRequest
	if err := json.Unmarshal([]byte(`{"hosts":["ab"]}`), &req); err != nil || req.RuStore != nil {
		t.Fatalf("%+v %v", req, err)
	}
	var old struct {
		Transaction string   `json:"transaction,omitempty"`
		Hosts       []string `json:"hosts,omitempty"`
	}
	if err := json.Unmarshal([]byte(`{"rustore":{"invoice":"1","purchase":"x"},"hosts":["ab"]}`), &old); err != nil || len(old.Hosts) != 1 {
		t.Fatalf("%+v %v", old, err)
	}
}

func TestRuStoreKeyFile(t *testing.T) {
	key, _ := rsa.GenerateKey(rand.Reader, 2048)
	pkcs8, _ := x509.MarshalPKCS8PrivateKey(key)
	b64 := base64.StdEncoding.EncodeToString
	for name, file := range map[string]string{
		"pkcs8":         `{"key_id":"1","private_key":"` + b64(pkcs8) + `"}`,
		"pkcs1":         `{"key_id":"1","private_key":"` + b64(x509.MarshalPKCS1PrivateKey(key)) + `"}`,
		"split in rows": `{"key_id":"1","private_key":"` + b64(pkcs8)[:64] + `\n` + b64(pkcs8)[64:] + `"}`,
	} {
		if _, err := parseRuStore([]byte(file), defaultRuStoreApp, http.DefaultClient); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
	}
	for name, file := range map[string]string{
		"not json":   `key`,
		"no key id":  `{"private_key":"` + b64(pkcs8) + `"}`,
		"not base64": `{"key_id":"1","private_key":"%%%"}`,
		"not a key":  `{"key_id":"1","private_key":"` + b64([]byte("hello")) + `"}`,
	} {
		if _, err := parseRuStore([]byte(file), defaultRuStoreApp, http.DefaultClient); err == nil {
			t.Fatalf("%s: read", name)
		}
	}
}

func TestRuStoreClientTrustsTheRussianRoot(t *testing.T) {
	c := rustoreHTTP(time.Second)
	pool := c.Transport.(*http.Transport).TLSClientConfig.RootCAs
	block, _ := pem.Decode(russianRootPEM)
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		t.Fatal(err)
	}
	if cert.Subject.CommonName != "Russian Trusted Root CA" {
		t.Fatalf("root: %q", cert.Subject.CommonName)
	}
	if _, err := cert.Verify(x509.VerifyOptions{Roots: pool}); err != nil {
		t.Fatalf("the pool does not hold the root: %v", err)
	}
}
