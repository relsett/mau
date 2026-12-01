package main

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/asn1"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"math/big"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// fakeAppStore is a certificate chain shaped like Apple's (root, intermediate and leaf with
// Apple's marks) that signs transactions as the App Store does.
type fakeAppStore struct {
	roots   *x509.CertPool
	leafKey *ecdsa.PrivateKey
	x5c     []string
}

func newFakeAppStore(t *testing.T, marks bool) *fakeAppStore {
	t.Helper()
	key := func() *ecdsa.PrivateKey {
		k, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
		if err != nil {
			t.Fatal(err)
		}
		return k
	}
	var serial int64
	cert := func(name string, ca bool, oid asn1.ObjectIdentifier, pub *ecdsa.PublicKey, parent *x509.Certificate, signer *ecdsa.PrivateKey) *x509.Certificate {
		serial++
		tmpl := &x509.Certificate{
			SerialNumber:          big.NewInt(serial),
			Subject:               pkix.Name{CommonName: name},
			NotBefore:             time.Date(2020, 1, 1, 0, 0, 0, 0, time.UTC),
			NotAfter:              time.Date(2040, 1, 1, 0, 0, 0, 0, time.UTC),
			IsCA:                  ca,
			BasicConstraintsValid: true,
			KeyUsage:              x509.KeyUsageDigitalSignature | x509.KeyUsageCertSign,
		}
		if marks && oid != nil {
			tmpl.ExtraExtensions = []pkix.Extension{{Id: oid, Value: []byte{5, 0}}}
		}
		if parent == nil {
			parent = tmpl
		}
		der, err := x509.CreateCertificate(rand.Reader, tmpl, parent, pub, signer)
		if err != nil {
			t.Fatal(err)
		}
		c, _ := x509.ParseCertificate(der)
		return c
	}
	rootKey, interKey, leafKey := key(), key(), key()
	root := cert("Root", true, nil, &rootKey.PublicKey, nil, rootKey)
	inter := cert("Intermediate", true, oidAppStoreIntermediate, &interKey.PublicKey, root, rootKey)
	leaf := cert("Leaf", false, oidAppStoreLeaf, &leafKey.PublicKey, inter, interKey)
	pool := x509.NewCertPool()
	pool.AddCert(root)
	b64 := base64.StdEncoding.EncodeToString
	return &fakeAppStore{roots: pool, leafKey: leafKey, x5c: []string{b64(leaf.Raw), b64(inter.Raw), b64(root.Raw)}}
}

func (f *fakeAppStore) sign(t *testing.T, tx map[string]any) string {
	t.Helper()
	enc := base64.RawURLEncoding
	h, _ := json.Marshal(map[string]any{"alg": "ES256", "x5c": f.x5c})
	p, _ := json.Marshal(tx)
	input := enc.EncodeToString(h) + "." + enc.EncodeToString(p)
	sum := sha256.Sum256([]byte(input))
	r, s, err := ecdsa.Sign(rand.Reader, f.leafKey, sum[:])
	if err != nil {
		t.Fatal(err)
	}
	sig := make([]byte, 64)
	r.FillBytes(sig[:32])
	s.FillBytes(sig[32:])
	return input + "." + enc.EncodeToString(sig)
}

func purchase(id string) map[string]any {
	return map[string]any{
		"transactionId": id, "originalTransactionId": id, "bundleId": "com.relsett.mau",
		"productId": defaultProduct, "purchaseDate": int64(1795000000000), "signedDate": int64(1795000000000),
		"environment": "Production", "type": "Non-Consumable",
	}
}

func TestAppleRootIsG3(t *testing.T) {
	block := appleRoots().Subjects()
	if len(block) != 1 || !strings.Contains(string(block[0]), "Apple Root CA - G3") {
		t.Fatalf("embedded root: %q", block)
	}
}

func TestVerifyTransaction(t *testing.T) {
	store := newFakeAppStore(t, true)
	jws := store.sign(t, purchase("2000000123"))
	tx, err := verifyTransaction(jws, store.roots)
	if err != nil || tx.OriginalTransactionID != "2000000123" || tx.ProductID != defaultProduct {
		t.Fatalf("good transaction: %+v %v", tx, err)
	}
	// Apple's real root does not know this chain.
	if _, err := verifyTransaction(jws, appleRoots()); err == nil {
		t.Fatal("a chain outside Apple's root verified")
	}
	// A changed payload breaks the signature.
	parts := strings.Split(jws, ".")
	other, _ := json.Marshal(purchase("2000000999"))
	forged := parts[0] + "." + base64.RawURLEncoding.EncodeToString(other) + "." + parts[2]
	if _, err := verifyTransaction(forged, store.roots); err == nil {
		t.Fatal("a forged payload verified")
	}
	// A chain without Apple's marks is not the App Store's.
	plain := newFakeAppStore(t, false)
	if _, err := verifyTransaction(plain.sign(t, purchase("1")), plain.roots); err == nil {
		t.Fatal("a chain without Apple's marks verified")
	}
	for _, bad := range []string{"", "a.b", "a.b.c", parts[0] + "." + parts[1] + ".AAAA"} {
		if _, err := verifyTransaction(bad, store.roots); err == nil {
			t.Fatalf("%q verified", bad)
		}
	}
}

func askRelay(s *server, id string) int {
	r := httptest.NewRequest(http.MethodPost, accessPath, nil)
	r.Header.Set("X-Iroh-Endpoint-Id", id)
	w := httptest.NewRecorder()
	s.access(w, r)
	if w.Code == http.StatusOK && w.Body.String() != "true" {
		return -1
	}
	return w.Code
}

func licenseOf(t *testing.T, w *httptest.ResponseRecorder) licenseReply {
	t.Helper()
	var r licenseReply
	if err := json.Unmarshal(w.Body.Bytes(), &r); err != nil {
		t.Fatalf("%d %s: %v", w.Code, w.Body, err)
	}
	return r
}

func TestRelayTrialThenLicense(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots = store.roots
	s.enforce = true
	t0 := time.Unix(1795000000, 0)
	now = func() time.Time { return t0 }
	phone, host := newMac(t), newMac(t)

	// Before the relay has seen it, the phone's trial has not started.
	if r := licenseOf(t, postAs(s, phone, licensePath, map[string]any{})); r.Licensed || r.TrialEnds != 0 || !r.Enforced {
		t.Fatalf("before: %+v", r)
	}
	// The first connection starts the trial; within it, both get in.
	if askRelay(s, phone.hex()) != 200 || askRelay(s, host.hex()) != 200 {
		t.Fatal("refused during the trial")
	}
	if r := licenseOf(t, postAs(s, phone, licensePath, map[string]any{})); r.TrialEnds != t0.Add(trialLength).Unix() {
		t.Fatalf("trial: %+v", r)
	}
	// 14 days, as the app and the listing say: still in on the 14th day.
	now = func() time.Time { return t0.Add(13*24*time.Hour + 23*time.Hour) }
	if askRelay(s, phone.hex()) != 200 || askRelay(s, host.hex()) != 200 {
		t.Fatal("refused on the trial's last day")
	}
	// Once the trial is over, neither does.
	now = func() time.Time { return t0.Add(trialLength + time.Minute) }
	if askRelay(s, phone.hex()) != http.StatusForbidden || askRelay(s, host.hex()) != http.StatusForbidden {
		t.Fatal("let in after the trial")
	}
	// Not enforced (until the app can buy it): noted, but let in.
	s.enforce = false
	if askRelay(s, phone.hex()) != 200 {
		t.Fatal("refused while not enforced")
	}
	s.enforce = true
	// A purchase licenses the phone and the host it names.
	jws := store.sign(t, purchase("2000000123"))
	w := postAs(s, phone, licensePath, map[string]any{"transaction": jws, "hosts": []string{host.hex(), "not hex"}})
	if r := licenseOf(t, w); w.Code != 200 || !r.Licensed {
		t.Fatalf("purchase: %d %+v", w.Code, r)
	}
	if askRelay(s, phone.hex()) != 200 || askRelay(s, host.hex()) != 200 {
		t.Fatal("licensed devices refused")
	}
	// A host added later joins the phone's license without the purchase sent again.
	host2 := newMac(t)
	askRelay(s, host2.hex())
	now = func() time.Time { return t0.Add(3 * trialLength) }
	if askRelay(s, host2.hex()) != http.StatusForbidden {
		t.Fatal("an unlicensed host got in")
	}
	postAs(s, phone, licensePath, map[string]any{"hosts": []string{host2.hex()}})
	if askRelay(s, host2.hex()) != 200 {
		t.Fatal("the licensed phone's new host refused")
	}
	// Someone else naming a host does not license it.
	stranger, host3 := newMac(t), newMac(t)
	postAs(s, stranger, licensePath, map[string]any{"hosts": []string{host3.hex()}})
	if s.state.licenseOf(host3.hex()) != "" {
		t.Fatal("an unlicensed phone licensed a host")
	}
}

func TestLicenseRefusesWrongPurchases(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots = store.roots
	phone := newMac(t)
	for name, change := range map[string]func(map[string]any){
		"another app":     func(p map[string]any) { p["bundleId"] = "com.example.other" },
		"another product": func(p map[string]any) { p["productId"] = "com.relsett.mau.tip" },
		"refunded":        func(p map[string]any) { p["revocationDate"] = int64(1795000001000) },
	} {
		p := purchase("2000000500")
		change(p)
		w := postAs(s, phone, licensePath, map[string]any{"transaction": store.sign(t, p)})
		if r := licenseOf(t, w); w.Code != http.StatusBadRequest || r.Licensed {
			t.Fatalf("%s: %d %+v", name, w.Code, r)
		}
	}
	// Unsigned callers (the shared token) cannot ask.
	if w := legacy(s, "198.51.100.7", licensePath, map[string]any{}); w.Code != http.StatusUnauthorized {
		t.Fatalf("legacy: %d", w.Code)
	}
}

func TestLicenseCoversALimitedNumberOfDevices(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots = store.roots
	jws := store.sign(t, purchase("2000000777"))
	full := false
	for i := 0; i < maxLicenseEndpoints/maxHostsPerRequest+2 && !full; i++ {
		phone := newMac(t)
		hosts := make([]string, maxHostsPerRequest)
		for j := range hosts {
			hosts[j] = newMac(t).hex()
		}
		w := postAs(s, phone, licensePath, map[string]any{"transaction": jws, "hosts": hosts})
		full = w.Code == http.StatusForbidden && licenseOf(t, w).Reason == "TooManyDevices"
	}
	if !full {
		t.Fatal("a shared purchase never filled up")
	}
	if n := len(s.state.data.Licenses["2000000777"].Endpoints); n != maxLicenseEndpoints {
		t.Fatalf("%d devices under the license", n)
	}
}

// A phone throwing a key away (Forget, another computer) releases its place on the license, so
// a full license takes its new key; nobody can release a key they do not hold.
func TestAReleasedKeyFreesItsPlace(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots, s.enforce = store.roots, true
	jws := store.sign(t, purchase("2000000888"))
	phones := make([]*mac, maxLicenseEndpoints)
	for i := range phones {
		phones[i] = newMac(t)
		if r := licenseOf(t, postAs(s, phones[i], licensePath, map[string]any{"transaction": jws})); !r.Licensed {
			t.Fatalf("phone %d: %+v", i, r)
		}
	}
	next := newMac(t)
	if w := postAs(s, next, licensePath, map[string]any{"transaction": jws}); w.Code != http.StatusForbidden {
		t.Fatalf("a full license took one more: %d", w.Code)
	}
	// Someone else's release, naming the old key, changes nothing: only the signer leaves.
	stranger := newMac(t)
	postAs(s, stranger, licensePath, map[string]any{"release": true, "hosts": []string{phones[0].hex()}})
	if s.state.licenseOf(phones[0].hex()) == "" {
		t.Fatal("a stranger released someone else's key")
	}
	// The old key, about to go, releases itself; the transaction it might carry does not keep it.
	w := postAs(s, phones[0], licensePath, map[string]any{"release": true, "transaction": jws})
	if r := licenseOf(t, w); w.Code != 200 || r.Licensed {
		t.Fatalf("release: %d %+v", w.Code, r)
	}
	if n := len(s.state.data.Licenses["2000000888"].Endpoints); n != maxLicenseEndpoints-1 {
		t.Fatalf("%d devices under the license after a release", n)
	}
	// Its trial does not start again: it stays known as it was.
	if !s.state.knownEndpoint(phones[0].hex()) {
		t.Fatal("a released key was forgotten")
	}
	if r := licenseOf(t, postAs(s, next, licensePath, map[string]any{"transaction": jws})); !r.Licensed {
		t.Fatalf("the new key did not take the freed place: %+v", r)
	}
	// Released twice, or unlicensed: nothing happens.
	if w := postAs(s, phones[0], licensePath, map[string]any{"release": true}); w.Code != 200 {
		t.Fatalf("second release: %d", w.Code)
	}
	if w := postAs(s, newMac(t), licensePath, map[string]any{"release": true}); w.Code != 200 {
		t.Fatalf("release of an unknown key: %d", w.Code)
	}
}

func TestAccessChecksItsInput(t *testing.T) {
	s, _, _ := setup(t)
	if askRelay(s, "") != http.StatusBadRequest || askRelay(s, "zz") != http.StatusBadRequest {
		t.Fatal("a bad endpoint id was answered")
	}
	r := httptest.NewRequest(http.MethodGet, accessPath, nil)
	w := httptest.NewRecorder()
	s.access(w, r)
	if w.Code != http.StatusNotFound {
		t.Fatalf("GET: %d", w.Code)
	}
}

func TestIdleUnlicensedDevicesAreForgotten(t *testing.T) {
	s, _, _ := setup(t)
	t0 := time.Unix(1795000000, 0)
	now = func() time.Time { return t0 }
	old := newMac(t).hex()
	askRelay(s, old)
	now = func() time.Time { return t0.Add(endpointIdle + time.Hour) }
	if n := s.state.forgetEndpoints(now().Add(-endpointIdle), now().Add(-licensedIdle)); n != 1 {
		t.Fatalf("forgot %d", n)
	}
}

func TestSandboxPurchasesLastAMonth(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots, s.enforce = store.roots, true
	bought := time.UnixMilli(1795000000000)
	now = func() time.Time { return bought.Add(time.Hour) }
	phone := newMac(t)
	p := purchase("2000000222")
	p["environment"] = "Sandbox"
	if r := licenseOf(t, postAs(s, phone, licensePath, map[string]any{"transaction": store.sign(t, p)})); !r.Licensed {
		t.Fatalf("sandbox purchase: %+v", r)
	}
	now = func() time.Time { return bought.Add(sandboxLicense + time.Hour) }
	if s.state.licenseOf(phone.hex()) != "" {
		t.Fatal("a sandbox purchase lasted past its month")
	}
	p["environment"] = "Xcode"
	other := newMac(t)
	if w := postAs(s, other, licensePath, map[string]any{"transaction": store.sign(t, purchase2(p))}); w.Code != http.StatusBadRequest {
		t.Fatalf("Xcode purchase: %d", w.Code)
	}
}

func purchase2(p map[string]any) map[string]any {
	p["transactionId"], p["originalTransactionId"] = "2000000333", "2000000333"
	return p
}

func TestARefundEndsTheLicense(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots, s.enforce = store.roots, true
	phone, host := newMac(t), newMac(t)
	postAs(s, phone, licensePath, map[string]any{"transaction": store.sign(t, purchase("2000000444")), "hosts": []string{host.hex()}})
	if s.state.licenseOf(host.hex()) == "" {
		t.Fatal("not licensed")
	}
	p := purchase("2000000444")
	p["revocationDate"] = int64(1795000100000)
	if w := postAs(s, phone, licensePath, map[string]any{"transaction": store.sign(t, p)}); w.Code != http.StatusBadRequest || licenseOf(t, w).Licensed {
		t.Fatalf("refund: %d %s", w.Code, w.Body)
	}
	if s.state.licenseOf(phone.hex()) != "" || s.state.licenseOf(host.hex()) != "" {
		t.Fatal("a refunded license still holds")
	}
	// The purchase from before the refund still verifies: sent again, it brings nothing back,
	// not even after a restart.
	before := store.sign(t, purchase("2000000444"))
	if w := postAs(s, phone, licensePath, map[string]any{"transaction": before}); w.Code != http.StatusBadRequest || licenseOf(t, w).Licensed {
		t.Fatalf("the pre-refund purchase again: %d %s", w.Code, w.Body)
	}
	path := filepath.Join(t.TempDir(), "state.json")
	s.state.path, s.state.dirty = path, true
	s.state.save()
	if s.state, _ = loadState(path); s.state == nil || s.state.revoked("2000000444") != 1795000100 {
		t.Fatal("the refund not kept across a restart")
	}
	if w := postAs(s, newMac(t), licensePath, map[string]any{"transaction": before}); w.Code != http.StatusBadRequest || licenseOf(t, w).Licensed {
		t.Fatalf("the pre-refund purchase after a restart: %d %s", w.Code, w.Body)
	}
	// Apple takes the refund back: a transaction it signed since, without a revocation,
	// licenses again.
	p = purchase("2000000444")
	p["signedDate"] = int64(1795000200000)
	if w := postAs(s, phone, licensePath, map[string]any{"transaction": store.sign(t, p)}); w.Code != http.StatusOK || !licenseOf(t, w).Licensed {
		t.Fatalf("after the refund was taken back: %d %s", w.Code, w.Body)
	}
}

// A flood of made-up devices at the relay is noted only so fast, and the ones left out are
// refused: let in unnoted, a fresh key every time would be free use for good.
func TestNewRelayDevicesAreNotedSlowly(t *testing.T) {
	s, _, _ := setup(t)
	s.enforce = true
	t0 := time.Unix(1795000000, 0)
	now = func() time.Time { return t0 }
	for i := range newEndpointsMinute + 10 {
		want := http.StatusOK
		if i >= newEndpointsMinute {
			want = http.StatusTooManyRequests
		}
		if c := askRelay(s, fmt.Sprintf("%064x", i)); c != want {
			t.Fatalf("device %d: %d, want %d", i, c, want)
		}
	}
	if n := len(s.state.data.Endpoints); n != newEndpointsMinute {
		t.Fatalf("%d noted, want %d", n, newEndpointsMinute)
	}
	// A known one gets in as ever.
	if c := askRelay(s, fmt.Sprintf("%064x", 0)); c != http.StatusOK {
		t.Fatalf("a noted device in its trial: %d", c)
	}
	// Not enforced, one left out still gets in (and is not noted).
	s.enforce = false
	if c := askRelay(s, fmt.Sprintf("%064x", newEndpointsMinute+1)); c != http.StatusOK {
		t.Fatalf("not enforced: %d", c)
	}
	s.enforce = true
	// A minute on, one left out is noted when it tries again, and its trial starts then.
	now = func() time.Time { return t0.Add(time.Minute) }
	id := fmt.Sprintf("%064x", newEndpointsMinute+5)
	if c := askRelay(s, id); c != http.StatusOK || !s.state.knownEndpoint(id) {
		t.Fatalf("a device left out, a minute later: %d", c)
	}
	if _, ends := s.state.standing(id, trialLength); ends != now().Add(trialLength).Unix() {
		t.Fatalf("its trial ends %d", ends)
	}
}

// A full store makes room by forgetting unlicensed devices past their trial, those seen least
// lately first; one with nothing to forget refuses new devices.
func TestAFullStoreForgetsDevicesPastTheirTrial(t *testing.T) {
	s, _, _ := setup(t)
	s.enforce = true
	oldMax, oldBatch := maxEndpoints, sweepBatch
	maxEndpoints, sweepBatch = 3, 1
	t.Cleanup(func() { maxEndpoints, sweepBatch = oldMax, oldBatch })
	t0 := time.Unix(1795000000, 0)
	at := func(d time.Duration) { now = func() time.Time { return t0.Add(d) } }
	at(0)
	dev := func(i int) string { return fmt.Sprintf("%064x", 0xd000+i) }
	for i := range 3 {
		if c := askRelay(s, dev(i)); c != http.StatusOK {
			t.Fatalf("device %d: %d", i, c)
		}
	}
	// All three in their trial: nothing to forget.
	if c := askRelay(s, dev(3)); c != http.StatusTooManyRequests || s.state.knownEndpoint(dev(3)) {
		t.Fatalf("a full store took a new device: %d", c)
	}
	// Device 0 is licensed; device 1 is past its trial and keeps trying (refused).
	s.state.data.Licenses["2000000999"] = &licenseInfo{Product: "p", Env: "Production", Endpoints: []string{dev(0)}}
	s.state.data.Endpoints[dev(0)].License = "2000000999"
	at(trialLength + time.Hour)
	if c := askRelay(s, dev(1)); c != http.StatusForbidden {
		t.Fatalf("past its trial: %d", c)
	}
	// Device 2, seen least lately, makes way; the licensed one and the one still trying stay.
	at(trialLength + 2*time.Hour)
	if c := askRelay(s, dev(3)); c != http.StatusOK {
		t.Fatalf("a new device once there is room: %d", c)
	}
	if s.state.knownEndpoint(dev(2)) || !s.state.knownEndpoint(dev(0)) || !s.state.knownEndpoint(dev(1)) {
		t.Fatal("the sweep forgot the wrong device")
	}
	if c := askRelay(s, dev(1)); c != http.StatusForbidden {
		t.Fatalf("a device kept past its trial got a new trial: %d", c)
	}
	// Next, the one past its trial; never the licensed one or one in its trial.
	if c := askRelay(s, dev(4)); c != http.StatusOK || s.state.knownEndpoint(dev(1)) {
		t.Fatalf("the next new device: %d", c)
	}
	// Now nothing to forget: refused, and no sweep again within the hour.
	at(trialLength + 2*time.Hour + time.Minute)
	if c := askRelay(s, dev(5)); c != http.StatusTooManyRequests || s.state.sweptEmptyAt != now().Unix() {
		t.Fatalf("nothing to forget: %d", c)
	}
	at(trialLength + 2*time.Hour + 30*time.Minute)
	if c := askRelay(s, dev(5)); c != http.StatusTooManyRequests || s.state.sweptEmptyAt != t0.Add(trialLength+2*time.Hour+time.Minute).Unix() {
		t.Fatalf("swept again within the hour: %d", c)
	}
	if !s.state.knownEndpoint(dev(0)) || !s.state.knownEndpoint(dev(3)) || !s.state.knownEndpoint(dev(4)) {
		t.Fatal("lost a licensed device or one in its trial")
	}
}

// While a flood spends the relay's budget for new devices, a phone's license request notes it
// and its hosts on a budget of its address's own, so they still get in, and their trial starts
// at their first connection.
func TestALicenseRequestNotesThePhoneAndItsHosts(t *testing.T) {
	s, _, _ := setup(t)
	s.enforce = true
	t0 := time.Unix(1795000000, 0)
	now = func() time.Time { return t0 }
	for i := range newEndpointsMinute {
		askRelay(s, fmt.Sprintf("%064x", 0xf000+i))
	}
	phone, host := newMac(t), newMac(t)
	if c := askRelay(s, phone.hex()); c != http.StatusTooManyRequests {
		t.Fatalf("during the flood: %d", c)
	}
	if w := postAs(s, phone, licensePath, map[string]any{"hosts": []string{host.hex()}}); w.Code != 200 {
		t.Fatalf("license: %d", w.Code)
	}
	if r := licenseOf(t, postAs(s, phone, licensePath, map[string]any{})); r.TrialEnds != 0 {
		t.Fatalf("noted, its trial started: %+v", r)
	}
	now = func() time.Time { return t0.Add(time.Second) }
	if askRelay(s, phone.hex()) != 200 || askRelay(s, host.hex()) != 200 {
		t.Fatal("noted devices refused")
	}
	if _, ends := s.state.standing(host.hex(), trialLength); ends != now().Add(trialLength).Unix() {
		t.Fatalf("the host's trial ends %d", ends)
	}
	// One address notes at most notedPerAddressHour an hour.
	hosts := func(from int) []string {
		var h []string
		for i := range maxHostsPerRequest {
			h = append(h, fmt.Sprintf("%064x", 0xe000+from+i))
		}
		return h
	}
	before := len(s.state.data.Endpoints)
	postAs(s, phone, licensePath, map[string]any{"hosts": hosts(0)})
	postAs(s, phone, licensePath, map[string]any{"hosts": hosts(maxHostsPerRequest)})
	if n := len(s.state.data.Endpoints) - before; n != notedPerAddressHour-2 {
		t.Fatalf("one address noted %d, want %d", n, notedPerAddressHour-2)
	}
}

// The rate at which new devices are noted cannot fill the store within a trial, so a full
// store always has devices past their trial to forget.
func TestEndpointLimitsFit(t *testing.T) {
	if trialLength != 14*24*time.Hour {
		t.Fatalf("the trial is %v: the app, the listing and the privacy policy must say the same", trialLength)
	}
	if trial := newEndpointsMinute * int(trialLength/time.Minute); trial >= maxEndpoints {
		t.Fatalf("a trial's worth of new devices (%d) fills the store (%d)", trial, maxEndpoints)
	}
}

func TestAFullLicenseMakesWayAndKeepsOthersDevices(t *testing.T) {
	s, _, _ := setup(t)
	store := newFakeAppStore(t, true)
	s.roots = store.roots
	t0 := time.Unix(1795000000, 0)
	now = func() time.Time { return t0 }
	jws := store.sign(t, purchase("2000000555"))
	phone := newMac(t)
	hosts := make([]string, maxLicenseEndpoints+3)
	for i := range hosts {
		hosts[i] = newMac(t).hex()
	}
	// More hosts than fit: the phone is in, the rest is said.
	s.state.addLicense("2000000555", &storeTransaction{ProductID: defaultProduct, Environment: "Production"}, sandboxLicense)
	n, err := s.state.bind("2000000555", append([]string{phone.hex()}, hosts...), maxLicenseEndpoints, slotIdle)
	if n != maxLicenseEndpoints || err != errLicenseFull || s.state.licenseOf(phone.hex()) == "" {
		t.Fatalf("bound %d, %v", n, err)
	}
	// A new phone, a month on: the devices not seen since make way.
	now = func() time.Time { return t0.Add(slotIdle + time.Hour) }
	askRelay(s, phone.hex())
	newPhone := newMac(t)
	w := postAs(s, newPhone, licensePath, map[string]any{"transaction": jws})
	if r := licenseOf(t, w); w.Code != 200 || !r.Licensed || s.state.licenseOf(phone.hex()) == "" {
		t.Fatalf("new phone on a full license: %d %+v", w.Code, r)
	}
	// Someone else's licensed device stays theirs.
	other := newMac(t)
	postAs(s, other, licensePath, map[string]any{"transaction": store.sign(t, purchase("2000000666"))})
	postAs(s, newPhone, licensePath, map[string]any{"hosts": []string{other.hex()}})
	if s.state.licenseOf(other.hex()) != "2000000666" {
		t.Fatal("a device moved off another person's license")
	}
}
