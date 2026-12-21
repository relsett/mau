// Command mau-push turns "agent finished / needs an answer" calls from the Mau Mac daemon into
// APNs alerts, and into FCM messages for Android (fcm.go). It listens on loopback behind Caddy
// (relay.driftstatic.com/mau-push/*).
//
// Each Mac signs its requests with its own key (the iroh endpoint key, ed25519):
//
//	Mau-Key: <hex public key>   Mau-Time: <unix seconds>   Mau-Nonce: <hex, 16-64 chars>
//	Mau-Signature: <hex ed25519 signature of signedMessage(method, path, time, nonce, body)>
//
// A request more than five minutes off our clock, or one whose nonce we have seen, is turned
// away, as is one dated before the server started (the nonces it saw went with the old
// process). Every limit counts per Mac as well as per address. Hosts from before signing send
// only the shared relay token (Authorization: Bearer); it ships inside every Mau binary, so it
// is public: those get small budgets of their own and cannot make broadcast channels.
//
// POST /mau-push/v1/send
// {"token":"<hex>","env":"sandbox"|"production","thread":"…","session":"…","data":{"e":"…"}}
// (an Android phone's: its FCM token and "env":"fcm"; channels and Live Activities are Apple's)
// → 200 {"ok":true}, 410 {"ok":false,"status":410,"reason":"Unregistered"} (drop the token),
// or 502 {"ok":false,"status":N,"reason":"…"} for any other APNs answer.
//
// An alert must carry its text sealed for the phone ("data":{"e":…}, see host/src/seal.rs):
// what Apple shows before the phone's notification extension opens it is always "Mau" and one
// of a few fixed status words (`fallbacks`), never text from the request.
//
// Optional fields:
//
//	"category":"…"                     an alert with action buttons
//	"kind":"liveactivity", "aps":{…}   a Live Activity start/update/end: aps goes out (with its
//	                             alert reduced to "Mau" and a status word, and its texts
//	                             required to be sealed), to the topic's .push-type.liveactivity,
//	                             with "priority" 5 or 10
//	"channel":"<base64>"         with "kind":"liveactivity" and no token: an update or end
//	                             broadcast on that channel (iOS 18+), "expiration" its unix
//	                             end (0: not stored for an offline phone)
//
// POST /mau-push/v1/channel {"env":"…"} → 200 {"ok":true,"channel":"<base64>"}: a new
// broadcast channel for Live Activities, keeping the latest message for an offline phone. A
// Live Activity started by push with "input-push-channel" takes its updates from it, with no
// token of its own to reach the Mac first. Signed requests only. Apple allows 10,000 channels
// per app and environment, so each Mac has at most `channelsPerMac` per environment (making
// another deletes its least recently used one), and channels nobody used for `channelIdle`
// are deleted.
//
// POST /mau-push/v1/channel/delete {"env":"…","channel":"…"} → 200 {"ok":true}: a channel the
// Mac no longer needs (its phone was forgotten).
//
// POST /mau-push/v1/license, the relay's access checks on 127.0.0.1:3351 and, for our other
// relays, POST /mau-push/v1/access with their secret: our relay's free trial and lifetime
// license (license.go). The owner's grants go through a socket only root reaches (admin.go).
// `mau-push access` is not this server but the gate next to each relay (access.go).
package main

import (
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

const (
	listenAddr        = "127.0.0.1:3350"
	sendPath          = "/mau-push/v1/send"
	channelPath       = "/mau-push/v1/channel"
	channelDeletePath = "/mau-push/v1/channel/delete"
	// Our relays, as a list signed off this server (push/relays): phones and hosts fetch it.
	relaysPath = "/mau-push/v1/relays"
	// Where push/relays puts it; the same file Caddy serves on a relay without this server.
	defaultRelaysFile = "/opt/mau-relays/relays.json"
	maxRelaysFile     = 64 << 10
	// The in-app purchase that licenses our relay for good.
	defaultProduct = "com.relsett.mau.relay"
	maxBody        = 8 << 10
	jwtLifetime    = 40 * time.Minute // APNs accepts 20–60 min
	collapseMax    = 64               // apns-collapse-id limit, bytes
	maxChannelID   = 200

	// A signed request this far off our clock is refused; its nonce is remembered this long.
	clockSkew = 5 * time.Minute

	// Signed sends, per minute: per device or channel, per Mac, per address (/64 for IPv6) and
	// in total.
	perTarget = 30
	perMac    = 60
	perIP     = 120
	allSigned = 6000
	// Signed requests of any kind, per minute, counted before their nonce is kept: per key and
	// per address. Each nonce stays for up to twice clockSkew, so this is also what one key or
	// one address can put into the nonce store.
	authPerKey = 120
	authPerIP  = 240
	// An IPv6 address counts as its /64, and its /48 gets this many times a /64's budget: a
	// tunnel broker hands anyone a /48, 65,536 /64s.
	wideFactor = 4
	// A key anyone can make costs nothing, so new ones are what is limited: a Mac makes one
	// for good.
	newMacsPerIPDay = 10
	newMacsHour     = 300

	// Sends with only the public shared token: hosts from before signing. A budget of their
	// own, so that they cannot starve the signed ones.
	legacyPerIP = 20
	legacyAll   = 600

	// Channels.
	channelsPerMac     = 4 // per environment: one per phone a Mac pushes to
	channelsPerMacHour = 12
	channelsPerIPHour  = 30
	channelsMinute     = 20
	channelIdle        = 30 * 24 * time.Hour
	// A Mac not heard from for this long is forgotten (and is new again if it comes back).
	macIdle = 180 * 24 * time.Hour
	// How many nonces we keep at most (each is a verified request inside clockSkew); past it
	// the oldest make way. One key keeps at most maxNoncesPerKey.
	maxNonces       = 1 << 18
	maxNoncesPerKey = 1024
)

var apnsHosts = map[string]string{
	"sandbox":    "https://api.sandbox.push.apple.com",
	"production": "https://api.push.apple.com",
}

// Where channels are made (broadcasts go to apnsHosts, under /4/broadcasts).
var manageHosts = map[string]string{
	"sandbox":    "https://api-manage-broadcast.sandbox.push.apple.com:2195",
	"production": "https://api-manage-broadcast.push.apple.com:2196",
}

// What an alert may say before the phone opens its sealed part: the Mac's own words for
// "done" and "needs your answer" (and a Live Activity's "working"), in the languages it has.
var fallbacks = map[string]bool{
	"Done": true, "Готово": true,
	"Needs your answer": true, "Нужен ответ": true,
	"Check on your computer": true, "Проверьте на компьютере": true,
	"Working": true, "Работает": true,
}

// now is swapped in tests.
var now = time.Now

func main() {
	log.SetFlags(0) // journald stamps lines itself
	if len(os.Args) > 1 && os.Args[1] == "access" {
		log.Fatal(runGate())
	}
	s, err := fromEnv()
	if err != nil {
		log.Fatal(err)
	}
	hs := &http.Server{
		Addr:              envOr("MAU_PUSH_LISTEN", listenAddr),
		Handler:           s,
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       10 * time.Second,
		WriteTimeout:      30 * time.Second,
		IdleTimeout:       2 * time.Minute,
	}
	// The relay's access checks: loopback only, never behind Caddy.
	as := &http.Server{
		Addr:              envOr("MAU_PUSH_ACCESS_LISTEN", accessAddr),
		Handler:           http.HandlerFunc(s.access),
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       5 * time.Second,
		WriteTimeout:      5 * time.Second,
	}
	go s.state.saveLoop()
	go s.gcLoop()
	// Only the relay uses it: pushes go on without it.
	go func() { log.Printf("relay access listener: %v", as.ListenAndServe()) }()
	// The owner's grants: systemd's RuntimeDirectory, which only this service and root reach.
	if dir := envOr("MAU_ADMIN_DIR", os.Getenv("RUNTIME_DIRECTORY")); dir != "" {
		go func() { log.Printf("admin socket: %v", s.serveAdmin(filepath.Join(dir, adminSocket))) }()
	}
	fcm := "off"
	if s.fcm != nil {
		fcm = s.fcm.project
	}
	rustore := "off"
	if s.rustore != nil {
		rustore = s.rustore.app
		go s.rustoreLoop()
	}
	log.Printf("listening on %s (relay access on %s, for other relays %v, enforced %v), topic %s, key %s, fcm %s, rustore %s, state %s", hs.Addr, as.Addr, s.accessSecret != "", s.enforce, s.topic, s.signer.keyID, fcm, rustore, s.state.path)
	log.Fatal(hs.ListenAndServe())
}

// envOr: the environment's value for k, or def when it is unset or empty.
func envOr(k, def string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return def
}

func fromEnv() (*server, error) {
	get := func(k, def string) string {
		if v := os.Getenv(k); v != "" {
			return v
		}
		return def
	}
	secret := os.Getenv("MAU_PUSH_TOKEN")
	if len(secret) < 16 {
		return nil, errors.New("MAU_PUSH_TOKEN is missing or too short")
	}
	keyID := os.Getenv("MAU_APNS_KEY_ID")
	if keyID == "" {
		return nil, errors.New("MAU_APNS_KEY_ID is missing")
	}
	pemData, err := os.ReadFile(os.Getenv("MAU_APNS_KEY_FILE"))
	if err != nil {
		return nil, fmt.Errorf("MAU_APNS_KEY_FILE: %w", err)
	}
	key, err := parseKey(pemData)
	if err != nil {
		return nil, err
	}
	// systemd's StateDirectory=: the Macs we know and the channels they made.
	dir := get("MAU_PUSH_STATE", os.Getenv("STATE_DIRECTORY"))
	if dir == "" {
		return nil, errors.New("MAU_PUSH_STATE (or systemd's STATE_DIRECTORY) is missing")
	}
	// The default transport negotiates HTTP/2 over TLS, which APNs requires.
	client := &http.Client{Transport: http.DefaultTransport.(*http.Transport).Clone(), Timeout: 15 * time.Second}
	signer := &jwtSigner{key: key, keyID: keyID, teamID: get("MAU_APNS_TEAM_ID", "GX2UMT3PY7")}
	s := newServer(secret, get("MAU_APNS_TOPIC", "com.relsett.mau"), signer, client, apnsHosts)
	s.started = now()
	s.manage = manageHosts
	s.product = get("MAU_LICENSE_PRODUCT", defaultProduct)
	s.enforce = os.Getenv("MAU_RELAY_ENFORCE") == "1"
	// What our other relays' gates ask with (remoteAccess); none: they cannot ask.
	if s.accessSecret = os.Getenv("MAU_ACCESS_SECRET"); s.accessSecret != "" && len(s.accessSecret) < 32 {
		return nil, errors.New("MAU_ACCESS_SECRET is too short")
	}
	s.relaysFile = get("MAU_RELAYS_FILE", defaultRelaysFile)
	// Android: a Firebase service account's JSON key. Without one, Android phones get nothing.
	if path := os.Getenv("MAU_FCM_KEY_FILE"); path != "" {
		// A key it cannot use leaves Android without alerts, not the iPhones too.
		if s.fcm, err = loadFCM(path, &http.Client{Timeout: 15 * time.Second}); err != nil {
			log.Printf("fcm off: %v", err)
		}
	}
	// Android's purchases: RuStore's API key. Without one, they wait on the phones.
	if path := os.Getenv("MAU_RUSTORE_KEY_FILE"); path != "" {
		if s.rustore, err = loadRuStore(path, get("MAU_RUSTORE_APP_ID", defaultRuStoreApp), &http.Client{Timeout: 15 * time.Second}); err != nil {
			log.Printf("rustore off: %v", err)
		}
	}
	if s.state, err = loadState(filepath.Join(dir, "state.json")); err != nil {
		return nil, err
	}
	if n := s.state.forgetOtherApps(s.topic); n > 0 {
		log.Printf("forgot %d channel(s) made for another app than %s", n, s.topic)
	}
	return s, nil
}

// parseKey reads the PKCS#8 .p8 file Apple hands out for token-based APNs auth.
func parseKey(data []byte) (*ecdsa.PrivateKey, error) {
	block, _ := pem.Decode(data)
	if block == nil {
		return nil, errors.New("APNs key: no PEM block")
	}
	k, err := x509.ParsePKCS8PrivateKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("APNs key: %w", err)
	}
	ek, ok := k.(*ecdsa.PrivateKey)
	if !ok || ek.Curve != elliptic.P256() {
		return nil, errors.New("APNs key: not a P-256 EC key")
	}
	return ek, nil
}

// jwtSigner makes the ES256 provider token and reuses it for jwtLifetime.
type jwtSigner struct {
	key           *ecdsa.PrivateKey
	keyID, teamID string

	mu     sync.Mutex
	token  string
	issued time.Time
}

func (j *jwtSigner) get() (string, error) {
	j.mu.Lock()
	defer j.mu.Unlock()
	t := now()
	if j.token != "" && t.Sub(j.issued) < jwtLifetime {
		return j.token, nil
	}
	enc := base64.RawURLEncoding
	header, _ := json.Marshal(map[string]string{"alg": "ES256", "kid": j.keyID})
	claims, _ := json.Marshal(map[string]any{"iss": j.teamID, "iat": t.Unix()})
	input := enc.EncodeToString(header) + "." + enc.EncodeToString(claims)
	sum := sha256.Sum256([]byte(input))
	r, s, err := ecdsa.Sign(rand.Reader, j.key, sum[:])
	if err != nil {
		return "", err
	}
	sig := make([]byte, 64) // JWS wants raw r||s, not ASN.1
	r.FillBytes(sig[:32])
	s.FillBytes(sig[32:])
	j.token, j.issued = input+"."+enc.EncodeToString(sig), t
	return j.token, nil
}

func (j *jwtSigner) reset() {
	j.mu.Lock()
	j.token = ""
	j.mu.Unlock()
}

// limit: at most max per fixed window of length per, counted under key.
type limit struct {
	key string
	max int
	per time.Duration
}

type window struct {
	index int64 // which window (time / per)
	per   time.Duration
	n     int
}

// limiter counts requests in fixed windows (a minute, an hour, a day) under keys: per device
// token, per Mac, per client address, in total.
type limiter struct {
	mu     sync.Mutex
	counts map[string]window
	calls  int
}

// allow says whether one more request fits every limit, and counts it only if it does: a
// refused request must not use up anyone else's budget (one flooding address would otherwise
// exhaust the total for everybody).
func (l *limiter) allow(limits ...limit) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	t := now().UnixNano()
	if l.counts == nil {
		l.counts = map[string]window{}
	}
	if l.calls++; l.calls%4096 == 0 {
		for k, w := range l.counts {
			if w.index != t/int64(w.per) {
				delete(l.counts, k)
			}
		}
	}
	current := func(x limit) window {
		w, idx := l.counts[x.key], t/int64(x.per)
		if w.index != idx || w.per != x.per {
			w = window{index: idx, per: x.per}
		}
		return w
	}
	for _, x := range limits {
		if current(x).n >= x.max {
			return false
		}
	}
	for _, x := range limits {
		w := current(x)
		w.n++
		l.counts[x.key] = w
	}
	return true
}

// clientIP is the caller's address as Caddy reports it, an IPv6 one as its /64 (one home or
// one server gets a whole /64). We listen on loopback only, so the header comes from Caddy;
// its last entry is the address Caddy itself saw.
func clientIP(r *http.Request) string {
	raw := r.RemoteAddr
	if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
		parts := strings.Split(xff, ",")
		raw = strings.TrimSpace(parts[len(parts)-1])
	} else if host, _, err := net.SplitHostPort(r.RemoteAddr); err == nil {
		raw = host
	}
	addr, err := netip.ParseAddr(raw)
	if err != nil {
		return raw
	}
	addr = addr.Unmap()
	if addr.Is6() {
		p, _ := addr.Prefix(64)
		return p.String()
	}
	return addr.String()
}

// widerNet: the /48 an IPv6 /64 from clientIP is in; "" for IPv4.
func widerNet(ip string) string {
	p, err := netip.ParsePrefix(ip)
	if err != nil || !p.Addr().Is6() {
		return ""
	}
	w, _ := p.Addr().Prefix(48)
	return w.String()
}

type server struct {
	secret string
	topic  string
	signer *jwtSigner
	client *http.Client
	hosts  map[string]string // env → APNs base URL; tests point both at a fake
	fcm    *fcmSender        // Android's "fcm" env; nil without MAU_FCM_KEY_FILE
	// RuStore's API, for Android's purchases (rustore.go); nil without MAU_RUSTORE_KEY_FILE.
	rustore *rustoreClient
	manage  map[string]string // env → channel management base URL
	limit   limiter
	state   *store
	// When the process started: nonces from before it are gone, so a request dated earlier
	// could be a replay (zero in tests: no such check).
	started time.Time

	// Our relay's license (license.go): Apple's root for App Store signatures, the product,
	// and whether a device past its trial without one is kept out.
	roots   *x509.CertPool
	product string
	enforce bool
	// What our other relays' gates send to ask (remoteAccessPath); "": they cannot.
	accessSecret string

	// The signed list of our relays served at relaysPath, as push/relays left it; "" serves none.
	relaysFile string
}

func newServer(secret, topic string, signer *jwtSigner, client *http.Client, hosts map[string]string) *server {
	return &server{secret: secret, topic: topic, signer: signer, client: client, hosts: hosts, manage: hosts, state: newStore(""),
		roots: appleRoots(), product: defaultProduct}
}

type sendRequest struct {
	Token    string          `json:"token"`
	Env      string          `json:"env"`
	Title    string          `json:"title"`
	Body     string          `json:"body"`
	Thread   string          `json:"thread"`
	Session  string          `json:"session"`
	Category string          `json:"category,omitempty"`
	Data     json.RawMessage `json:"data,omitempty"`
	Kind     string          `json:"kind,omitempty"`
	APS      json.RawMessage `json:"aps,omitempty"`
	Priority int             `json:"priority,omitempty"`
	Channel  string          `json:"channel,omitempty"`
	// Expiration is a broadcast's unix end: kept for a phone offline until then.
	Expiration int64 `json:"expiration,omitempty"`
}

type result struct {
	OK      bool   `json:"ok"`
	Status  int    `json:"status,omitempty"`
	Reason  string `json:"reason,omitempty"`
	Channel string `json:"channel,omitempty"`
}

type payload struct {
	APS struct {
		Alert struct {
			Title string `json:"title"`
			Body  string `json:"body"`
		} `json:"alert"`
		Sound    string `json:"sound"`
		ThreadID string `json:"thread-id,omitempty"`
		Category string `json:"category,omitempty"`
		// Always: the phone's notification extension replaces the text with the sealed one,
		// and shows nothing of a push it cannot open.
		MutableContent int `json:"mutable-content"`
	} `json:"aps"`
	Session string          `json:"session,omitempty"`
	Data    json.RawMessage `json:"data,omitempty"`
}

// serveRelays hands out the signed list of our relays as it is on disk: it is signed, so this
// server only passes it on (and cannot change it). Read on each request: push/relays replaces
// it with a rename, and a phone or a host asks every few hours at most.
func (s *server) serveRelays(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		reply(w, http.StatusMethodNotAllowed, result{Reason: "MethodNotAllowed"})
		return
	}
	var doc []byte
	f, err := os.Open(s.relaysFile)
	if err == nil {
		doc, err = io.ReadAll(io.LimitReader(f, maxRelaysFile+1))
		f.Close()
	}
	if err != nil || len(doc) == 0 || len(doc) > maxRelaysFile {
		reply(w, http.StatusNotFound, result{Reason: "NotFound"})
		return
	}
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "max-age=300")
	w.Write(doc)
}

func reply(w http.ResponseWriter, code int, r result) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(r)
}

// caller is who sent a request: a Mac by its key, or (mac "") a host with the shared token.
type caller struct {
	mac  string // hex public key
	ip   string
	wide string // an IPv6 address's /48, "" for IPv4
}

// perAddress: a limit for the caller's address and, for IPv6, wideFactor times it for its /48.
func (c caller) perAddress(prefix string, max int, per time.Duration) []limit {
	l := []limit{{prefix + ":" + c.ip, max, per}}
	if c.wide != "" {
		l = append(l, limit{prefix + "-48:" + c.wide, max * wideFactor, per})
	}
	return l
}

// short names a Mac in the log: enough to tell them apart and to block one.
func (c caller) short() string {
	if c.mac == "" {
		return "legacy"
	}
	return c.mac[:12]
}

// signedMessage is what a Mac signs: the method, the path as it sent it, its clock, a fresh
// nonce, and the body's SHA-256. host/src/push.rs builds the same.
func signedMessage(method, path, ts, nonce string, body []byte) []byte {
	sum := sha256.Sum256(body)
	return []byte("mau-push-v1\n" + method + "\n" + path + "\n" + ts + "\n" + nonce + "\n" + hex.EncodeToString(sum[:]))
}

// authenticate checks a signed request (or, from hosts from before signing, the shared token).
// A Mac's (asMac) is noted, and new Macs are limited; a phone asking about its license is not
// one.
func (s *server) authenticate(r *http.Request, body []byte, asMac bool) (caller, int, string) {
	c := caller{ip: clientIP(r)}
	c.wide = widerNet(c.ip)
	key := r.Header.Get("Mau-Key")
	if key == "" {
		if subtle.ConstantTimeCompare([]byte(r.Header.Get("Authorization")), []byte("Bearer "+s.secret)) != 1 {
			return c, http.StatusUnauthorized, "Unauthorized"
		}
		return c, 0, ""
	}
	ts, nonce, sigHex := r.Header.Get("Mau-Time"), r.Header.Get("Mau-Nonce"), r.Header.Get("Mau-Signature")
	pub, err1 := hex.DecodeString(key)
	sig, err2 := hex.DecodeString(sigHex)
	_, err3 := hex.DecodeString(nonce)
	sec, err4 := strconv.ParseInt(ts, 10, 64)
	if err1 != nil || err2 != nil || err3 != nil || err4 != nil || len(pub) != ed25519.PublicKeySize ||
		len(sig) != ed25519.SignatureSize || len(nonce) < 16 || len(nonce) > 64 {
		return c, http.StatusUnauthorized, "BadSignature"
	}
	if d := now().Sub(time.Unix(sec, 0)); d > clockSkew || d < -clockSkew || sec < s.started.Unix() {
		return c, http.StatusUnauthorized, "StaleTime"
	}
	if !ed25519.Verify(pub, signedMessage(r.Method, r.URL.Path, ts, nonce, body), sig) {
		return c, http.StatusUnauthorized, "BadSignature"
	}
	c.mac = strings.ToLower(key)
	nonce = strings.ToLower(nonce)
	// A replay is turned away before it counts: replaying a captured request must not use
	// up its Mac's budget.
	if s.state.seenNonce(c.mac, nonce) {
		return c, http.StatusUnauthorized, "Replay"
	}
	// Counted before the nonce is kept: keys cost nothing, and a flood of them must not fill
	// the nonce store.
	if !s.limit.allow(append(c.perAddress("auth-ip", authPerIP, time.Minute), limit{"auth-m:" + c.mac, authPerKey, time.Minute})...) {
		if s.limit.allow(limit{"auth-log:" + c.ip, 1, time.Minute}) { // a flood, not a line each
			log.Printf("auth %s ip=%s rate limited", c.short(), c.ip)
		}
		return c, http.StatusTooManyRequests, "RateLimited"
	}
	switch s.state.useNonce(c.mac, nonce, time.Unix(sec, 0).Add(clockSkew)) {
	case nonceSeen:
		return c, http.StatusUnauthorized, "Replay"
	case nonceKeyFull:
		return c, http.StatusTooManyRequests, "RateLimited"
	}
	if !asMac {
		return c, 0, ""
	}
	if !s.state.knownMac(c.mac) {
		if !s.limit.allow(append(c.perAddress("nm-ip", newMacsPerIPDay, 24*time.Hour), limit{"nm-all", newMacsHour, time.Hour})...) {
			log.Printf("new mac %s ip=%s refused: too many new ones", c.short(), c.ip)
			return c, http.StatusTooManyRequests, "RateLimited"
		}
		log.Printf("new mac %s ip=%s", c.short(), c.ip)
	}
	s.state.sawMac(c.mac)
	return c, 0, ""
}

func (s *server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path
	if path == relaysPath {
		s.serveRelays(w, r)
		return
	}
	if path == remoteAccessPath {
		s.remoteAccess(w, r)
		return
	}
	if path != sendPath && path != channelPath && path != channelDeletePath && path != licensePath {
		reply(w, http.StatusNotFound, result{Reason: "NotFound"})
		return
	}
	if r.Method != http.MethodPost {
		w.Header().Set("Allow", http.MethodPost)
		reply(w, http.StatusMethodNotAllowed, result{Reason: "MethodNotAllowed"})
		return
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxBody))
	if err != nil {
		if _, ok := errors.AsType[*http.MaxBytesError](err); ok {
			reply(w, http.StatusRequestEntityTooLarge, result{Reason: "BodyTooLarge"})
		} else {
			reply(w, http.StatusBadRequest, result{Reason: "BadBody"})
		}
		return
	}
	who, code, reason := s.authenticate(r, body, path != licensePath)
	if code != 0 {
		if code == http.StatusUnauthorized && r.Header.Get("Mau-Key") != "" {
			log.Printf("auth ip=%s: %s", who.ip, reason)
		}
		reply(w, code, result{Reason: reason})
		return
	}
	if path == licensePath {
		s.handleLicense(w, body, who)
		return
	}
	var req sendRequest
	if err := json.Unmarshal(body, &req); err != nil {
		reply(w, http.StatusBadRequest, result{Reason: "BadJSON"})
		return
	}
	if _, ok := s.hosts[req.Env]; !ok && !(req.Env == fcmEnv && s.fcm != nil && path == sendPath) {
		reply(w, http.StatusBadRequest, result{Reason: "BadEnv"})
		return
	}
	switch path {
	case channelPath:
		s.createChannel(w, r, req.Env, who)
	case channelDeletePath:
		s.deleteChannel(w, r, req, who)
	default:
		s.handleSend(w, r, req, who)
	}
}

func (s *server) handleSend(w http.ResponseWriter, r *http.Request, req sendRequest, who caller) {
	if req.Kind != "" && req.Kind != "liveactivity" || req.Env == fcmEnv && (req.Kind != "" || req.Channel != "") {
		reply(w, http.StatusBadRequest, result{Reason: "BadKind"})
		return
	}
	var sub string // the channel a Live Activity start subscribes to
	if len(req.Data) > 0 && !isObject(req.Data) {
		reply(w, http.StatusBadRequest, result{Reason: "BadData"})
		return
	}
	if req.Kind == "liveactivity" {
		aps, ok := cleanLiveAPS(req.APS)
		if !ok {
			reply(w, http.StatusBadRequest, result{Reason: "BadAPS"})
			return
		}
		req.APS = aps
		// A start subscribes the activity to a channel: that is a use of it too, and only
		// of one the Mac may use (otherwise the start goes out without it).
		if sub = subscribedChannel(req.APS); sub != "" && !s.state.canBroadcast(sub, req.Env, who.mac) {
			req.APS, sub = withoutChannel(req.APS), ""
		}
	} else if !sealed(req.Data) {
		// Nothing for the phone to open: it would show only what came through here.
		reply(w, http.StatusBadRequest, result{Reason: "Unsealed"})
		return
	}
	// What the send goes to: a device, or (a Live Activity) a channel.
	target := "t:" + req.Token
	if req.Channel != "" {
		if req.Kind != "liveactivity" || req.Token != "" || !validChannelID(req.Channel) {
			reply(w, http.StatusBadRequest, result{Reason: "BadChannelId"})
			return
		}
		if !s.state.canBroadcast(req.Channel, req.Env, who.mac) {
			reply(w, http.StatusBadRequest, result{Reason: "BadChannelId"})
			return
		}
		target = "c:" + req.Channel
	} else if req.Env == fcmEnv {
		// Not "BadDeviceToken": the Mac tries a token Apple calls that in the other environment.
		if !validFCMToken(req.Token) {
			reply(w, http.StatusBadRequest, result{Reason: "BadToken"})
			return
		}
	} else if !validDeviceToken(req.Token) {
		reply(w, http.StatusBadRequest, result{Reason: "BadDeviceToken"})
		return
	}
	limits := []limit{{target, perTarget, time.Minute}}
	if who.mac != "" {
		limits = append(limits, limit{"m:" + who.mac, perMac, time.Minute}, limit{"all", allSigned, time.Minute})
		limits = append(limits, who.perAddress("ip", perIP, time.Minute)...)
	} else {
		limits = append(limits, limit{"legacy", legacyAll, time.Minute})
		limits = append(limits, who.perAddress("lip", legacyPerIP, time.Minute)...)
	}
	if !s.limit.allow(limits...) {
		log.Printf("send env=%s mac=%s ip=%s rate limited", req.Env, who.short(), who.ip)
		reply(w, http.StatusTooManyRequests, result{Reason: "RateLimited"})
		return
	}
	// Only a request that passed the limits is noted as a use of its channel (which may hand
	// one from before signing to this Mac). Checked again: another request may have changed it.
	if req.Channel != "" && !s.state.mayBroadcast(req.Channel, req.Env, who.mac) {
		reply(w, http.StatusBadRequest, result{Reason: "BadChannelId"})
		return
	}
	if sub != "" && !s.state.mayBroadcast(sub, req.Env, who.mac) {
		req.APS = withoutChannel(req.APS)
	}

	start := now()
	// The push should go out even if the Mac hangs up; the client timeout bounds it.
	ctx := context.WithoutCancel(r.Context())
	var status int
	var reason string
	var err error
	if req.Env == fcmEnv {
		status, reason, err = s.fcm.send(ctx, req)
	} else {
		status, reason, err = s.send(ctx, s.hosts[req.Env], req)
	}
	if err != nil {
		reason = err.Error()
	}
	kind := "alert"
	if req.Channel != "" {
		kind = "broadcast"
	} else if req.Kind != "" {
		kind = req.Kind
	}
	log.Printf("send env=%s %s mac=%s status=%d reason=%q %dms", req.Env, kind, who.short(), status, reason, now().Sub(start).Milliseconds())
	// A channel Apple no longer has: forgotten here, and gone for the Mac (it makes a new one).
	if req.Channel != "" && err == nil && channelGone(status, reason) {
		s.state.dropChannel(req.Channel)
		status = http.StatusGone
	}
	switch {
	case err != nil:
		reply(w, http.StatusBadGateway, result{Reason: reason})
	case status == http.StatusOK:
		reply(w, http.StatusOK, result{OK: true})
	case status == http.StatusGone:
		reply(w, http.StatusGone, result{Status: status, Reason: reason})
	default:
		reply(w, http.StatusBadGateway, result{Status: status, Reason: reason})
	}
}

func isObject(raw json.RawMessage) bool {
	var m map[string]json.RawMessage
	return len(raw) > 0 && json.Unmarshal(raw, &m) == nil
}

// sealed: data carries "e", the sealed part, as base64.
func sealed(data json.RawMessage) bool {
	var d struct {
		E string `json:"e"`
	}
	if json.Unmarshal(data, &d) != nil || len(d.E) < 40 {
		return false
	}
	_, err := base64.StdEncoding.DecodeString(d.E)
	return err == nil
}

// fallback is what an alert may say outside its sealed part.
func fallback(body string) string {
	if fallbacks[body] {
		return body
	}
	return ""
}

// cleanLiveAPS checks a Live Activity's aps and returns it as it goes out. Only what the host
// sends (host/src/push.rs `send_live`, the app's MauAttributes) may be in it, each value of
// its kind: its alert says "Mau" and a status word, the texts the widget shows (rows' titles
// and questions) must be sealed ("e:…") or empty, a row's status is one of three words and
// its id a session id, and the usage labels ("5h", "7d") may only be short words.
func cleanLiveAPS(raw json.RawMessage) (json.RawMessage, bool) {
	var aps map[string]json.RawMessage
	if len(raw) == 0 || json.Unmarshal(raw, &aps) != nil || aps == nil {
		return nil, false
	}
	for k, v := range aps {
		ok := false
		switch k {
		case "timestamp", "stale-date", "dismissal-date":
			ok = isNumber(v)
		case "event":
			ok = oneOf(v, "start", "update", "end")
		case "attributes-type":
			ok = oneOf(v, "MauAttributes")
		case "attributes":
			var m map[string]json.RawMessage
			ok = json.Unmarshal(v, &m) == nil && m != nil && len(m) == 0
		case "input-push-channel":
			var c string
			ok = json.Unmarshal(v, &c) == nil && validChannelID(c)
		case "alert":
			var alert struct {
				Body string `json:"body"`
			}
			json.Unmarshal(v, &alert)
			aps[k], _ = json.Marshal(map[string]string{"title": "Mau", "body": fallback(alert.Body)})
			ok = true
		case "content-state":
			aps[k], ok = cleanContentState(v)
		}
		if !ok {
			return nil, false
		}
	}
	out, err := json.Marshal(aps)
	return out, err == nil
}

// cleanContentState: {"rows":[{id,title,status,detail,since}…],"usage":[{agent,label,used}…]}
// and nothing else, as it goes out.
func cleanContentState(raw json.RawMessage) (json.RawMessage, bool) {
	var cs map[string]json.RawMessage
	if json.Unmarshal(raw, &cs) != nil || cs == nil {
		return nil, false
	}
	sealedText := func(v json.RawMessage) bool {
		var s *string
		return json.Unmarshal(v, &s) == nil && (s == nil || *s == "" || strings.HasPrefix(*s, "e:"))
	}
	for k, v := range cs {
		var items []map[string]json.RawMessage
		if (k != "rows" && k != "usage") || json.Unmarshal(v, &items) != nil {
			return nil, false
		}
		for _, item := range items {
			for f, fv := range item {
				ok := false
				switch k + "." + f {
				case "rows.id":
					// One of another shape (a newer Herdr's pane ids?) goes out as a digest:
					// still the row's identity, and no text.
					var id string
					if ok = json.Unmarshal(fv, &id) == nil; ok && !sessionID(id) {
						sum := sha256.Sum256([]byte(id))
						item[f], _ = json.Marshal("x:" + hex.EncodeToString(sum[:8]))
					}
				case "rows.title", "rows.detail":
					ok = sealedText(fv)
				case "rows.status":
					ok = oneOf(fv, "working", "blocked", "done")
				case "rows.since", "usage.used":
					ok = isNumber(fv) || string(fv) == "null" // NaN, as the host writes it
				case "usage.agent":
					var w string
					ok = json.Unmarshal(fv, &w) == nil && word(w, 16)
				case "usage.label":
					var w string
					ok = json.Unmarshal(fv, &w) == nil && word(w, 12)
				}
				if !ok {
					return nil, false
				}
			}
		}
		cs[k], _ = json.Marshal(items)
	}
	out, err := json.Marshal(cs)
	return out, err == nil
}

func isNumber(v json.RawMessage) bool {
	var x any
	if json.Unmarshal(v, &x) != nil {
		return false
	}
	_, ok := x.(float64)
	return ok
}

// oneOf: v is a JSON string, one of words.
func oneOf(v json.RawMessage, words ...string) bool {
	var s string
	return json.Unmarshal(v, &s) == nil && slices.Contains(words, s)
}

// sessionID: what the host names a session by ("tmux:%3", "herdr:w1:p2"), nothing longer.
func sessionID(s string) bool {
	if s == "" || len(s) > 64 {
		return false
	}
	for _, c := range []byte(s) {
		if !('0' <= c && c <= '9' || 'a' <= c && c <= 'z' || 'A' <= c && c <= 'Z' || strings.IndexByte(":%_.@-", c) >= 0) {
			return false
		}
	}
	return true
}

// subscribedChannel: the channel a Live Activity start subscribes to, if any.
func subscribedChannel(aps json.RawMessage) string {
	var a struct {
		Channel string `json:"input-push-channel"`
	}
	json.Unmarshal(aps, &a)
	if !validChannelID(a.Channel) {
		return ""
	}
	return a.Channel
}

func withoutChannel(aps json.RawMessage) json.RawMessage {
	var m map[string]json.RawMessage
	json.Unmarshal(aps, &m)
	delete(m, "input-push-channel")
	out, _ := json.Marshal(m)
	return out
}

// word: at most n ASCII letters and digits.
func word(s string, n int) bool {
	if len(s) > n {
		return false
	}
	for _, c := range []byte(s) {
		if !('0' <= c && c <= '9' || 'a' <= c && c <= 'z' || 'A' <= c && c <= 'Z') {
			return false
		}
	}
	return true
}

func (s *server) send(ctx context.Context, host string, req sendRequest) (int, string, error) {
	var body []byte
	topic, pushType, priority := s.topic, "alert", "10"
	if req.Kind == "liveactivity" {
		body, _ = json.Marshal(map[string]json.RawMessage{"aps": req.APS})
		topic, pushType = s.topic+".push-type.liveactivity", "liveactivity"
		if req.Priority == 5 {
			priority = "5"
		}
	} else {
		var p payload
		p.APS.Alert.Title, p.APS.Alert.Body = "Mau", fallback(req.Body)
		p.APS.Sound, p.APS.ThreadID = "default", req.Thread
		p.APS.Category, p.APS.MutableContent = req.Category, 1
		p.Session, p.Data = req.Session, req.Data
		body, _ = json.Marshal(p)
	}

	path := "/3/device/" + req.Token
	if req.Channel != "" {
		path = "/4/broadcasts/apps/" + s.topic
	}
	hr, err := http.NewRequestWithContext(ctx, http.MethodPost, host+path, bytes.NewReader(body))
	if err != nil {
		return 0, "", err
	}
	hr.Header.Set("Content-Type", "application/json")
	hr.Header.Set("apns-push-type", pushType)
	hr.Header.Set("apns-priority", priority)
	if req.Channel != "" {
		hr.Header.Set("apns-channel-id", req.Channel)
		hr.Header.Set("apns-expiration", fmt.Sprint(max(req.Expiration, 0)))
	} else {
		hr.Header.Set("apns-topic", topic)
	}
	if c := truncate(req.Thread, collapseMax); c != "" && req.Kind == "" {
		hr.Header.Set("apns-collapse-id", c)
	}
	resp, err := s.do(hr)
	if err != nil {
		return 0, "", err
	}
	defer resp.Body.Close()
	return resp.StatusCode, apnsReason(resp, s.signer), nil
}

// do signs and sends one request to Apple.
func (s *server) do(hr *http.Request) (*http.Response, error) {
	jwt, err := s.signer.get()
	if err != nil {
		return nil, err
	}
	hr.Header.Set("Authorization", "bearer "+jwt)
	resp, err := s.client.Do(hr)
	if err != nil {
		if ue, ok := errors.AsType[*url.Error](err); ok {
			err = ue.Err // drop the URL: it carries the device token
		}
		return nil, err
	}
	return resp, nil
}

// apnsReason reads Apple's reason for a failure (and drains the body).
func apnsReason(resp *http.Response, signer *jwtSigner) string {
	var apnsErr struct {
		Reason string `json:"reason"`
	}
	if resp.StatusCode/100 != 2 {
		json.NewDecoder(io.LimitReader(resp.Body, 4<<10)).Decode(&apnsErr)
		if apnsErr.Reason == "ExpiredProviderToken" {
			signer.reset()
		}
	}
	io.Copy(io.Discard, io.LimitReader(resp.Body, 4<<10))
	return apnsErr.Reason
}

// channelGone: Apple's answer says the channel does not exist (any more).
func channelGone(status int, reason string) bool {
	return status == http.StatusGone || status == http.StatusNotFound ||
		status == http.StatusBadRequest && (reason == "BadChannelId" || reason == "ChannelNotRegistered")
}

// createChannel makes a Live Activity broadcast channel that keeps the latest message for a
// phone that is offline when it goes out. A Mac at its limit loses its least recently used one.
func (s *server) createChannel(w http.ResponseWriter, r *http.Request, env string, who caller) {
	host, ok := s.manage[env]
	if !ok {
		reply(w, http.StatusBadRequest, result{Reason: "BadEnv"})
		return
	}
	if who.mac == "" {
		// The shared token is public: channels count against Apple's limit for the whole app.
		reply(w, http.StatusForbidden, result{Reason: "SignedOnly"})
		return
	}
	if !s.limit.allow(append(who.perAddress("ch-ip", channelsPerIPHour, time.Hour), limit{"ch-m:" + who.mac, channelsPerMacHour, time.Hour}, limit{"ch-all", channelsMinute, time.Minute})...) {
		log.Printf("channel env=%s mac=%s ip=%s rate limited", env, who.short(), who.ip)
		reply(w, http.StatusTooManyRequests, result{Reason: "RateLimited"})
		return
	}
	ctx := context.WithoutCancel(r.Context())
	for _, old := range s.state.overCap(who.mac, env, channelsPerMac-1) {
		if status, reason, err := s.removeChannel(ctx, env, old); err != nil || status/100 != 2 && !channelGone(status, reason) {
			log.Printf("channel env=%s mac=%s: deleting the oldest: %d %q %v", env, who.short(), status, reason, err)
			reply(w, http.StatusTooManyRequests, result{Reason: "TooManyChannels"})
			return
		}
	}
	body := `{"message-storage-policy":1,"push-type":"LiveActivity"}`
	hr, err := http.NewRequestWithContext(ctx, http.MethodPost, host+"/1/apps/"+s.topic+"/channels", strings.NewReader(body))
	if err != nil {
		reply(w, http.StatusBadGateway, result{Reason: err.Error()})
		return
	}
	hr.Header.Set("Content-Type", "application/json")
	resp, err := s.do(hr)
	if err != nil {
		log.Printf("channel env=%s: %v", env, err)
		reply(w, http.StatusBadGateway, result{Reason: err.Error()})
		return
	}
	defer resp.Body.Close()
	id := resp.Header.Get("apns-channel-id")
	reason := apnsReason(resp, s.signer)
	log.Printf("channel env=%s mac=%s status=%d reason=%q", env, who.short(), resp.StatusCode, reason)
	if resp.StatusCode != http.StatusCreated || !validChannelID(id) {
		reply(w, http.StatusBadGateway, result{Status: resp.StatusCode, Reason: reason})
		return
	}
	s.state.addChannel(id, env, who.mac, s.topic)
	reply(w, http.StatusOK, result{OK: true, Channel: id})
}

// deleteChannel: the Mac is done with one of its channels.
func (s *server) deleteChannel(w http.ResponseWriter, r *http.Request, req sendRequest, who caller) {
	if who.mac == "" {
		reply(w, http.StatusForbidden, result{Reason: "SignedOnly"})
		return
	}
	if !validChannelID(req.Channel) {
		reply(w, http.StatusBadRequest, result{Reason: "BadChannelId"})
		return
	}
	if owner, ok := s.state.owner(req.Channel); ok && owner != "" && owner != who.mac {
		reply(w, http.StatusForbidden, result{Reason: "NotYourChannel"})
		return
	}
	if !s.limit.allow(limit{"chd-m:" + who.mac, channelsPerMacHour, time.Hour}, limit{"chd-all", channelsMinute, time.Minute}) {
		reply(w, http.StatusTooManyRequests, result{Reason: "RateLimited"})
		return
	}
	status, reason, err := s.removeChannel(context.WithoutCancel(r.Context()), req.Env, req.Channel)
	log.Printf("channel delete env=%s mac=%s status=%d reason=%q", req.Env, who.short(), status, reason)
	switch {
	case err != nil:
		reply(w, http.StatusBadGateway, result{Reason: err.Error()})
	case status/100 == 2 || channelGone(status, reason):
		reply(w, http.StatusOK, result{OK: true})
	default:
		reply(w, http.StatusBadGateway, result{Status: status, Reason: reason})
	}
}

// removeChannel deletes a channel at Apple, and here once Apple no longer has it.
func (s *server) removeChannel(ctx context.Context, env, id string) (int, string, error) {
	host, ok := s.manage[env]
	if !ok {
		return 0, "", errors.New("bad env")
	}
	hr, err := http.NewRequestWithContext(ctx, http.MethodDelete, host+"/1/apps/"+s.topic+"/channels", nil)
	if err != nil {
		return 0, "", err
	}
	hr.Header.Set("apns-channel-id", id)
	resp, err := s.do(hr)
	if err != nil {
		return 0, "", err
	}
	defer resp.Body.Close()
	reason := apnsReason(resp, s.signer)
	if resp.StatusCode/100 == 2 || channelGone(resp.StatusCode, reason) {
		s.state.dropChannel(id)
	}
	return resp.StatusCode, reason, nil
}

// gcLoop deletes channels nobody used for channelIdle and forgets Macs gone for macIdle, an
// hour apart; once a day it also learns of channels made before we kept track of them (by
// hosts from before signing), so those go too once unused.
func (s *server) gcLoop() {
	time.Sleep(time.Minute)
	for i := 0; ; i++ {
		s.gc(context.Background(), i%24 == 0)
		time.Sleep(time.Hour)
	}
}

func (s *server) gc(ctx context.Context, sweep bool) {
	if sweep {
		for env, host := range s.manage {
			ids, err := s.listChannels(ctx, host)
			if err != nil {
				log.Printf("gc: listing channels in %s: %v", env, err)
				continue
			}
			if n := s.state.adopt(ids, env, s.topic); n > 0 {
				log.Printf("gc: %d channel(s) in %s from before", n, env)
			}
		}
	}
	idle := s.state.idleChannels(now().Add(-channelIdle))
	for id, env := range idle {
		status, reason, err := s.removeChannel(ctx, env, id)
		log.Printf("gc: idle channel in %s: %d %q %v", env, status, reason, err)
	}
	if n := s.state.forgetMacs(now().Add(-macIdle)); n > 0 {
		log.Printf("gc: forgot %d mac(s)", n)
	}
	if n := s.state.forgetEndpoints(now().Add(-endpointIdle), now().Add(-licensedIdle)); n > 0 {
		log.Printf("gc: forgot %d relay device(s)", n)
	}
}

// listChannels: every channel the app has in one environment.
func (s *server) listChannels(ctx context.Context, host string) ([]string, error) {
	hr, err := http.NewRequestWithContext(ctx, http.MethodGet, host+"/1/apps/"+s.topic+"/all-channels", nil)
	if err != nil {
		return nil, err
	}
	resp, err := s.do(hr)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("%d %s", resp.StatusCode, apnsReason(resp, s.signer))
	}
	var all struct {
		Channels []string `json:"channels"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 4<<20)).Decode(&all); err != nil {
		return nil, err
	}
	ids := all.Channels[:0]
	for _, id := range all.Channels {
		if validChannelID(id) {
			ids = append(ids, id)
		}
	}
	return ids, nil
}

// validChannelID: base64, so safe in a header.
func validChannelID(c string) bool {
	if c == "" || len(c) > maxChannelID {
		return false
	}
	for _, ch := range []byte(c) {
		if !('0' <= ch && ch <= '9' || 'a' <= ch && ch <= 'z' || 'A' <= ch && ch <= 'Z' || ch == '+' || ch == '/' || ch == '=') {
			return false
		}
	}
	return true
}

// validDeviceToken also keeps the token safe to put into the URL path.
func validDeviceToken(t string) bool {
	if len(t) < 64 || len(t) > 200 {
		return false
	}
	for _, c := range []byte(t) {
		if !('0' <= c && c <= '9' || 'a' <= c && c <= 'f' || 'A' <= c && c <= 'F') {
			return false
		}
	}
	return true
}

// truncate cuts s to at most n bytes without splitting a UTF-8 character.
func truncate(s string, n int) string {
	if len(s) <= n {
		return s
	}
	for n > 0 && !utf8.RuneStart(s[n]) {
		n--
	}
	return s[:n]
}
