package main

// Android phones buy the same lifetime license through RuStore (its Pay SDK), and send it as
// "rustore" in the license request: {"invoice":"<invoiceId>","purchase":"<purchaseId>",
// "sandbox":true|false}. Neither is signed by anyone, so we ask RuStore's public API about the
// invoice (GET /public/v2/invoices/{invoiceId}, the sandbox one for a test purchase) and take it
// only if it is our app's, for our product, paid (CONFIRMED), and its purchase id is the one the
// phone sent: the invoice id is a plain number, the purchase id a random UUID only the buyer has.
// A refunded invoice (REFUNDED, or REFUNDING) ends its license like an App Store refund; we learn
// of it when a phone sends it again, or from rustoreLoop, which asks about every RuStore license
// once a day (RuStore's server notifications would need an endpoint of their own: not worth it).
//
// The API takes a JWE token, asked for with the key the owner makes in RuStore Console (API
// RuStore → Create key, for this app and only the method "Получение данных платежа по
// идентификатору (v2)"): POST /public/auth/ with keyId, a timestamp and their SHA512withRSA
// signature. The token lasts 900 s and is kept until shortly before. The key comes from
// MAU_RUSTORE_KEY_FILE, a JSON file {"key_id":"…","private_key":"<base64 PKCS#8, as the console
// shows it>"}; without it, a RuStore purchase is not taken (the phone keeps it and sends it again).
//
// RuStore's API is signed by the Russian Trusted Root CA (the Ministry of Digital Development's),
// which no system or Go root store has: rustoreHTTP trusts it, and only it, for that client alone.

import (
	"bytes"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha512"
	"crypto/tls"
	"crypto/x509"
	_ "embed"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"strings"
	"sync"
	"time"
)

const (
	rustoreBase = "https://public-api-m.rustore.ru"
	// Mau's app in RuStore Console (the number in its URL); MAU_RUSTORE_APP_ID for another.
	defaultRuStoreApp = "2063810853"
	// A license bought in RuStore is kept under its invoice id with this before it, so it never
	// meets an App Store transaction id or a grant.
	rustorePrefix = "rustore-"
	// …and this after it for a sandbox (test) purchase.
	rustoreSandboxMark = "sandbox-"
	// Its env: lifetime like the App Store's "Production"; a sandbox one lasts sandboxLicense.
	rustoreEnv        = "RuStore"
	rustoreSandboxEnv = "RuStoreSandbox"
	// How long a purchase RuStore confirmed is taken again without asking it.
	rustoreRecheck = 24 * time.Hour
	// Calls to RuStore's API a phone's requests may make in an hour (one per purchase sent
	// unless it was checked within rustoreRecheck), and three times that from one address.
	rustoreAsksHour = 10
	// An access token is used until this long before it expires (900 s).
	rustoreTokenMargin = time.Minute
)

// errStoreUnreachable: RuStore did not answer (or not as it should): the purchase is neither
// taken nor refused (the answer says "StoreUnreachable"), and the phone sends it again later.
var errStoreUnreachable = errors.New("RuStore unreachable")

// rustorePurchase is what the phone sends of a RuStore purchase (ProductPurchaseResult).
type rustorePurchase struct {
	Invoice  string `json:"invoice"`
	Purchase string `json:"purchase"`
	Sandbox  bool   `json:"sandbox,omitempty"`
}

func (p *rustorePurchase) valid() bool {
	if len(p.Invoice) == 0 || len(p.Invoice) > 20 || len(p.Purchase) < 8 || len(p.Purchase) > 64 {
		return false
	}
	for _, c := range p.Invoice {
		if c < '0' || c > '9' {
			return false
		}
	}
	for _, c := range strings.ToLower(p.Purchase) {
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c == '-') {
			return false
		}
	}
	return true
}

// license: the id it is kept under. Sandbox invoices are numbered apart from real ones, so
// theirs is marked: a real purchase never meets a test one with the same number.
func (p *rustorePurchase) license() string {
	if p.Sandbox {
		return rustorePrefix + rustoreSandboxMark + p.Invoice
	}
	return rustorePrefix + p.Invoice
}

// rustoreInvoice is what we read of RuStore's answer about an invoice.
type rustoreInvoice struct {
	InvoiceID   json.Number `json:"invoiceId"`
	InvoiceDate string      `json:"invoiceDate"`
	RefundDate  string      `json:"refundDate"`
	Status      string      `json:"invoiceStatus"`
	AppID       json.Number `json:"appId"`
	PurchaseID  string      `json:"purchaseId"`
	PaymentInfo *struct {
		PaymentDate string `json:"paymentDate"`
	} `json:"paymentInfo"`
	Order *struct {
		ItemCode string `json:"itemCode"`
	} `json:"order"`
}

// refunded: the money went back (or is going back): the license ends. REVERSED is a hold
// released, which a one-step purchase never is; taken as a refund all the same.
func (inv *rustoreInvoice) refunded() bool {
	s := strings.ToUpper(inv.Status)
	return s == "REFUNDED" || s == "REFUNDING" || s == "REVERSED"
}

// failed: never paid and never will be (cancelled, refused by the bank, timed out).
func (inv *rustoreInvoice) failed() bool {
	s := strings.ToUpper(inv.Status)
	return s == "CANCELLED" || s == "REJECTED" || s == "EXPIRED"
}

// paid: when it was paid (unix), or when the invoice was made if RuStore does not say.
func (inv *rustoreInvoice) paid() int64 {
	for _, d := range []string{inv.paymentDate(), inv.InvoiceDate} {
		if t, err := time.Parse(time.RFC3339, d); err == nil {
			return t.Unix()
		}
	}
	return now().Unix()
}

func (inv *rustoreInvoice) paymentDate() string {
	if inv.PaymentInfo == nil {
		return ""
	}
	return inv.PaymentInfo.PaymentDate
}

// refundedAt: when it was refunded (unix), or now if RuStore does not say yet (REFUNDING).
func (inv *rustoreInvoice) refundedAt() int64 {
	if t, err := time.Parse(time.RFC3339, inv.RefundDate); err == nil {
		return t.Unix()
	}
	return now().Unix()
}

type rustoreClient struct {
	keyID  string
	key    *rsa.PrivateKey
	app    string
	base   string // tests point it at a fake
	client *http.Client

	mu      sync.Mutex
	token   string
	expires time.Time
	// What RuStore last said of each purchase (by its license id); lost on a restart, which only
	// means asking once more.
	checked map[string]rustoreCheck
}

type rustoreKeyFile struct {
	KeyID      string `json:"key_id"`
	PrivateKey string `json:"private_key"`
}

//go:embed russian-trusted-root-ca.pem
var russianRootPEM []byte

// rustoreHTTP: a client that trusts only the Russian Trusted Root CA, which signs RuStore's API.
func rustoreHTTP(timeout time.Duration) *http.Client {
	pool := x509.NewCertPool()
	if !pool.AppendCertsFromPEM(russianRootPEM) {
		panic("russian-trusted-root-ca.pem: no certificate")
	}
	t := http.DefaultTransport.(*http.Transport).Clone()
	t.TLSClientConfig = &tls.Config{RootCAs: pool, MinVersion: tls.VersionTLS12}
	return &http.Client{Transport: t, Timeout: timeout}
}

// loadRuStore reads the API key at path (MAU_RUSTORE_KEY_FILE).
func loadRuStore(path, app string, client *http.Client) (*rustoreClient, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("MAU_RUSTORE_KEY_FILE: %w", err)
	}
	return parseRuStore(data, app, client)
}

func parseRuStore(data []byte, app string, client *http.Client) (*rustoreClient, error) {
	var kf rustoreKeyFile
	if err := json.Unmarshal(data, &kf); err != nil {
		return nil, fmt.Errorf("RuStore key: %w", err)
	}
	if kf.KeyID == "" || kf.PrivateKey == "" {
		return nil, errors.New(`RuStore key: not {"key_id":…,"private_key":…}`)
	}
	der, err := base64.StdEncoding.DecodeString(strings.Join(strings.Fields(kf.PrivateKey), ""))
	if err != nil {
		return nil, fmt.Errorf("RuStore key: private_key is not base64: %w", err)
	}
	var key *rsa.PrivateKey
	if k, err := x509.ParsePKCS8PrivateKey(der); err == nil {
		key, _ = k.(*rsa.PrivateKey)
	} else if k, err := x509.ParsePKCS1PrivateKey(der); err == nil {
		key = k
	}
	if key == nil {
		return nil, errors.New("RuStore key: private_key is not an RSA key")
	}
	if app == "" {
		return nil, errors.New("RuStore: no app id")
	}
	return &rustoreClient{keyID: kf.KeyID, key: key, app: app, base: rustoreBase, client: client, checked: map[string]rustoreCheck{}}, nil
}

// rustoreAnswer is how RuStore's API wraps every answer.
type rustoreAnswer struct {
	Code    string          `json:"code"`
	Message string          `json:"message"`
	Body    json.RawMessage `json:"body"`
}

// accessToken: the JWE token, kept until shortly before it expires.
func (r *rustoreClient) accessToken() (string, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.token != "" && now().Before(r.expires) {
		return r.token, nil
	}
	// The format of RuStore's own examples: milliseconds and the zone as ±hh:mm.
	ts := now().Format("2006-01-02T15:04:05.000-07:00")
	sum := sha512.Sum512([]byte(r.keyID + ts))
	sig, err := rsa.SignPKCS1v15(rand.Reader, r.key, crypto.SHA512, sum[:])
	if err != nil {
		return "", err
	}
	req, _ := json.Marshal(map[string]string{"keyId": r.keyID, "timestamp": ts, "signature": base64.StdEncoding.EncodeToString(sig)})
	resp, err := r.client.Post(r.base+"/public/auth/", "application/json", bytes.NewReader(req))
	if err != nil {
		return "", fmt.Errorf("%w: auth: %v", errStoreUnreachable, err)
	}
	defer resp.Body.Close()
	var a rustoreAnswer
	if err := json.NewDecoder(io.LimitReader(resp.Body, 64<<10)).Decode(&a); err != nil {
		return "", fmt.Errorf("%w: auth: %d", errStoreUnreachable, resp.StatusCode)
	}
	var body struct {
		JWE string `json:"jwe"`
		TTL int64  `json:"ttl"`
	}
	if resp.StatusCode != http.StatusOK || !strings.EqualFold(a.Code, "OK") || json.Unmarshal(a.Body, &body) != nil || body.JWE == "" {
		return "", fmt.Errorf("%w: auth: %d %s %s", errStoreUnreachable, resp.StatusCode, a.Code, a.Message)
	}
	ttl := time.Duration(body.TTL) * time.Second
	if ttl <= 0 {
		ttl = 900 * time.Second
	}
	r.token, r.expires = body.JWE, now().Add(ttl-rustoreTokenMargin)
	return r.token, nil
}

// invoice asks RuStore about an invoice. Not found: (nil, nil).
func (r *rustoreClient) invoice(id string, sandbox bool) (*rustoreInvoice, error) {
	path := "/public/v2/invoices/"
	if sandbox {
		path = "/public/sandbox/v2/invoices/"
	}
	for try := 0; ; try++ {
		token, err := r.accessToken()
		if err != nil {
			return nil, err
		}
		req, _ := http.NewRequest(http.MethodGet, r.base+path+id, nil)
		req.Header.Set("Public-Token", token)
		resp, err := r.client.Do(req)
		if err != nil {
			return nil, fmt.Errorf("%w: %v", errStoreUnreachable, err)
		}
		var a rustoreAnswer
		derr := json.NewDecoder(io.LimitReader(resp.Body, 64<<10)).Decode(&a)
		resp.Body.Close()
		code := strings.ToUpper(a.Code)
		switch {
		case code == "NOT_FOUND", resp.StatusCode == http.StatusNotFound && derr == nil && code == "ERROR":
			// RuStore's own word: for an unknown invoice it answers 404 with code "ERROR" and
			// "Not found invoice by id = …" (a bare 404 from something in front of it is no answer).
			return nil, nil
		case (resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusForbidden) && try == 0:
			// The token may have ended early: once more with a new one.
			r.mu.Lock()
			r.token = ""
			r.mu.Unlock()
			continue
		case derr != nil || resp.StatusCode != http.StatusOK || code != "OK":
			return nil, fmt.Errorf("%w: invoice: %d %s %s", errStoreUnreachable, resp.StatusCode, a.Code, a.Message)
		}
		var inv rustoreInvoice
		if err := json.Unmarshal(a.Body, &inv); err != nil {
			return nil, fmt.Errorf("%w: invoice: %v", errStoreUnreachable, err)
		}
		return &inv, nil
	}
}

// rustoreCheck: RuStore's word on a purchase, with the purchase id it was asked with (the
// invoice id alone is a plain number anyone can send).
type rustoreCheck struct {
	at       time.Time
	purchase string
	refunded bool
}

// recent: what RuStore said of the purchase within rustoreRecheck, if it was asked with the
// same purchase id.
func (r *rustoreClient) recent(license, purchase string) (rustoreCheck, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	c, ok := r.checked[license]
	return c, ok && now().Sub(c.at) < rustoreRecheck && strings.EqualFold(c.purchase, purchase)
}

// noteChecked keeps what RuStore said; with purchase "" it forgets it, so RuStore is asked again.
func (r *rustoreClient) noteChecked(license, purchase string, refunded bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if purchase == "" {
		delete(r.checked, license)
		return
	}
	r.checked[license] = rustoreCheck{at: now(), purchase: purchase, refunded: refunded}
}

// takeRuStore checks the phone's RuStore purchase and keeps it as a license; returns the
// license's id. errStoreUnreachable: ask again later; any other error: refused.
func (s *server) takeRuStore(p *rustorePurchase, who caller) (string, error) {
	if s.rustore == nil {
		return "", fmt.Errorf("%w: no RuStore key here", errStoreUnreachable)
	}
	if !p.valid() {
		return "", errors.New("not a RuStore purchase")
	}
	id := p.license()
	// RuStore asked lately about this purchase, with this purchase id: no need to ask again. A
	// refunded one is not asked about every time its phone sends it.
	if c, ok := s.rustore.recent(id, p.Purchase); ok {
		if c.refunded {
			return "", errors.New("purchase refunded")
		}
		if s.state.hasLicense(id) {
			if !s.state.holds(id) {
				return "", errors.New("purchase ended")
			}
			return id, nil
		}
	}
	if !s.limit.allow(append(who.perAddress("rustore-ip", 3*rustoreAsksHour, time.Hour), limit{"rustore:" + who.mac, rustoreAsksHour, time.Hour})...) {
		return "", fmt.Errorf("%w: asked too often", errStoreUnreachable)
	}
	inv, err := s.rustore.invoice(p.Invoice, p.Sandbox)
	if err != nil {
		return "", err
	}
	switch {
	case inv == nil:
		// Right after the payment RuStore's API may not know the invoice yet: asked again
		// later, not refused (a made-up number only costs its sender's asks).
		return "", fmt.Errorf("%w: invoice not found (yet)", errStoreUnreachable)
	case inv.AppID.String() != s.rustore.app:
		return "", fmt.Errorf("invoice of app %s", inv.AppID)
	case !strings.EqualFold(inv.PurchaseID, p.Purchase):
		return "", errors.New("not the invoice's purchase")
	case inv.Order == nil || inv.Order.ItemCode != s.product:
		return "", errors.New("invoice for another product")
	case inv.refunded():
		s.rustore.noteChecked(id, p.Purchase, true)
		if n := s.state.revoke(id, inv.refundedAt()); n > 0 {
			log.Printf("license …%s refunded: %d device(s) left it", last4(id), n)
		}
		return "", errors.New("purchase refunded")
	case inv.failed():
		return "", fmt.Errorf("invoice %s", inv.Status)
	case !strings.EqualFold(inv.Status, "CONFIRMED"):
		// Still being paid (created, processing, held): asked again later.
		return "", fmt.Errorf("%w: invoice %s", errStoreUnreachable, inv.Status)
	}
	// RuStore says it is paid now: a refund noted before did not go through.
	if s.state.revoked(id) != 0 {
		s.state.unrevoke(id)
		log.Printf("license …%s: refund taken back", last4(id))
	}
	env := rustoreEnv
	if p.Sandbox {
		env = rustoreSandboxEnv
	}
	s.state.addLicense(id, &storeTransaction{ProductID: s.product, Environment: env, PurchaseDate: inv.paid() * 1000}, sandboxLicense)
	s.rustore.noteChecked(id, p.Purchase, false)
	if !s.state.holds(id) {
		// A sandbox purchase past its month.
		return "", errors.New("purchase ended")
	}
	return id, nil
}

// rustoreLoop asks RuStore about every license bought there soon after the start and then once
// a day, so a refund ends its license even if no phone sends the purchase again (and a server
// restarted more often than daily still checks).
func (s *server) rustoreLoop() {
	time.Sleep(5 * time.Minute)
	for {
		s.recheckRuStore(time.Second)
		time.Sleep(rustoreRecheck)
	}
}

// recheckRuStore asks about each RuStore license in turn, `pause` apart; returns how many ended.
func (s *server) recheckRuStore(pause time.Duration) int {
	ended := 0
	for _, lic := range s.state.licenses("") {
		invoice, ok := strings.CutPrefix(lic.ID, rustorePrefix)
		if !ok {
			continue
		}
		invoice, sandbox := strings.CutPrefix(invoice, rustoreSandboxMark)
		inv, err := s.rustore.invoice(invoice, sandbox)
		if err != nil {
			log.Printf("license …%s: %v", last4(lic.ID), err)
		} else if inv != nil && inv.refunded() {
			s.rustore.noteChecked(lic.ID, "", false)
			if n := s.state.revoke(lic.ID, inv.refundedAt()); n > 0 {
				log.Printf("license …%s refunded: %d device(s) left it", last4(lic.ID), n)
			}
			ended++
		}
		time.Sleep(pause)
	}
	return ended
}
