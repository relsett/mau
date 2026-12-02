package main

// Android phones get their alerts through Firebase Cloud Messaging (HTTP v1), as env "fcm".
// The request is the same as for APNs; what goes to Google is less: a data message with the
// sealed part ("e"), nothing else. No title, no text, no category, no session or thread:
// the app opens the sealed part itself and builds the notification from it, and shows nothing
// of a message it cannot open. A data message (not a "notification" one) is what lets it.
//
// The server authenticates as a Firebase service account: a JWT signed with its RSA key is
// exchanged for an OAuth2 access token (RFC 7523), kept until shortly before it expires. The
// account's JSON comes from MAU_FCM_KEY_FILE; without it, "fcm" is not an environment here.

import (
	"bytes"
	"context"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"
	"sync"
	"time"
)

const (
	fcmEnv   = "fcm"
	fcmScope = "https://www.googleapis.com/auth/firebase.messaging"
	fcmBase  = "https://fcm.googleapis.com"
	// An access token is used until this long before Google says it expires.
	fcmTokenMargin = 5 * time.Minute
	// What an access token lasts when Google does not say (it says 3600 s).
	fcmTokenDefault = time.Hour
)

type fcmSender struct {
	project  string
	email    string
	keyID    string
	key      *rsa.PrivateKey
	tokenURL string
	base     string // tests point it at a fake
	client   *http.Client

	mu      sync.Mutex
	access  string
	expires time.Time
}

// serviceAccount is the part of a Firebase service account's JSON key we use.
type serviceAccount struct {
	Type         string `json:"type"`
	ProjectID    string `json:"project_id"`
	PrivateKeyID string `json:"private_key_id"`
	PrivateKey   string `json:"private_key"`
	ClientEmail  string `json:"client_email"`
	TokenURI     string `json:"token_uri"`
}

// loadFCM reads the service account's JSON key at path.
func loadFCM(path string, client *http.Client) (*fcmSender, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("MAU_FCM_KEY_FILE: %w", err)
	}
	return parseFCM(data, client)
}

func parseFCM(data []byte, client *http.Client) (*fcmSender, error) {
	var sa serviceAccount
	if err := json.Unmarshal(data, &sa); err != nil {
		return nil, fmt.Errorf("FCM key: %w", err)
	}
	if sa.Type != "service_account" || sa.ProjectID == "" || sa.ClientEmail == "" {
		return nil, errors.New("FCM key: not a service account's key (type, project_id, client_email)")
	}
	if sa.TokenURI == "" {
		sa.TokenURI = "https://oauth2.googleapis.com/token"
	}
	if u, err := url.Parse(sa.TokenURI); err != nil || u.Scheme != "https" || u.Host == "" {
		return nil, errors.New("FCM key: token_uri is not an https URL")
	}
	block, _ := pem.Decode([]byte(sa.PrivateKey))
	if block == nil {
		return nil, errors.New("FCM key: no PEM private_key")
	}
	k, err := x509.ParsePKCS8PrivateKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("FCM key: %w", err)
	}
	rk, ok := k.(*rsa.PrivateKey)
	if !ok {
		return nil, errors.New("FCM key: not an RSA key")
	}
	return &fcmSender{project: sa.ProjectID, email: sa.ClientEmail, keyID: sa.PrivateKeyID, key: rk,
		tokenURL: sa.TokenURI, base: fcmBase, client: client}, nil
}

// assertion is the signed JWT the access token is asked for with.
func (f *fcmSender) assertion(t time.Time) (string, error) {
	enc := base64.RawURLEncoding
	h := map[string]string{"alg": "RS256", "typ": "JWT"}
	if f.keyID != "" {
		h["kid"] = f.keyID
	}
	header, _ := json.Marshal(h)
	claims, _ := json.Marshal(map[string]any{
		"iss": f.email, "scope": fcmScope, "aud": f.tokenURL, "iat": t.Unix(), "exp": t.Add(time.Hour).Unix(),
	})
	input := enc.EncodeToString(header) + "." + enc.EncodeToString(claims)
	sum := sha256.Sum256([]byte(input))
	sig, err := rsa.SignPKCS1v15(rand.Reader, f.key, crypto.SHA256, sum[:])
	if err != nil {
		return "", err
	}
	return input + "." + enc.EncodeToString(sig), nil
}

// token is an access token, the one in hand while it has fcmTokenMargin left. Sends wait for
// one exchange rather than each making its own.
func (f *fcmSender) token(ctx context.Context) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	t := now()
	if f.access != "" && t.Before(f.expires.Add(-fcmTokenMargin)) {
		return f.access, nil
	}
	jwt, err := f.assertion(t)
	if err != nil {
		return "", err
	}
	form := url.Values{"grant_type": {"urn:ietf:params:oauth:grant-type:jwt-bearer"}, "assertion": {jwt}}
	hr, err := http.NewRequestWithContext(ctx, http.MethodPost, f.tokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return "", err
	}
	hr.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	resp, err := f.client.Do(hr)
	if err != nil {
		return "", plainErr(err)
	}
	defer resp.Body.Close()
	var got struct {
		AccessToken string `json:"access_token"`
		ExpiresIn   int64  `json:"expires_in"`
		Error       string `json:"error"`
	}
	json.NewDecoder(io.LimitReader(resp.Body, 16<<10)).Decode(&got)
	if resp.StatusCode != http.StatusOK || got.AccessToken == "" {
		return "", fmt.Errorf("FCM access token: %d %s", resp.StatusCode, got.Error)
	}
	life := fcmTokenDefault
	if got.ExpiresIn > 0 {
		life = time.Duration(got.ExpiresIn) * time.Second
	}
	f.access, f.expires = got.AccessToken, t.Add(life)
	return f.access, nil
}

func (f *fcmSender) reset() {
	f.mu.Lock()
	f.access = ""
	f.mu.Unlock()
}

// send delivers one alert. A token FCM says is gone or not this app's comes back as 410, as
// APNs' Unregistered does, so the Mac drops it; any other failure keeps FCM's status.
func (f *fcmSender) send(ctx context.Context, req sendRequest) (int, string, error) {
	// Not even the category: it would tell Google a question from a finished turn (the app
	// reads what it needs from the sealed part).
	data := map[string]string{"e": sealedText(req.Data)}
	// "high": a message the phone shows as a notification may wake it from Doze.
	body, _ := json.Marshal(map[string]any{"message": map[string]any{
		"token": req.Token, "data": data, "android": map[string]any{"priority": "high"},
	}})
	var status int
	var reason string
	// Once more with a fresh access token if Google no longer takes the one in hand.
	for range 2 {
		access, err := f.token(ctx)
		if err != nil {
			return 0, "", err
		}
		hr, err := http.NewRequestWithContext(ctx, http.MethodPost, f.base+"/v1/projects/"+url.PathEscape(f.project)+"/messages:send", bytes.NewReader(body))
		if err != nil {
			return 0, "", err
		}
		hr.Header.Set("Content-Type", "application/json")
		hr.Header.Set("Authorization", "Bearer "+access)
		resp, err := f.client.Do(hr)
		if err != nil {
			return 0, "", plainErr(err)
		}
		status, reason = resp.StatusCode, fcmReason(resp)
		resp.Body.Close()
		if status != http.StatusUnauthorized {
			break
		}
		f.reset()
	}
	if status == http.StatusOK {
		return status, "", nil
	}
	if fcmGone(reason) {
		return http.StatusGone, reason, nil
	}
	return status, reason, nil
}

// fcmReason reads FCM's error: its FcmError code (UNREGISTERED, SENDER_ID_MISMATCH, …), or the
// status, and "INVALID_TOKEN" for an INVALID_ARGUMENT about the token itself.
func fcmReason(resp *http.Response) string {
	defer io.Copy(io.Discard, io.LimitReader(resp.Body, 16<<10))
	if resp.StatusCode/100 == 2 {
		return ""
	}
	var e struct {
		Error struct {
			Status  string `json:"status"`
			Message string `json:"message"`
			Details []struct {
				Type       string `json:"@type"`
				ErrorCode  string `json:"errorCode"`
				Violations []struct {
					Field string `json:"field"`
				} `json:"fieldViolations"`
			} `json:"details"`
		} `json:"error"`
	}
	json.NewDecoder(io.LimitReader(resp.Body, 16<<10)).Decode(&e)
	code := e.Error.Status
	for _, d := range e.Error.Details {
		if d.ErrorCode != "" {
			code = d.ErrorCode
		}
	}
	if code == "INVALID_ARGUMENT" {
		// "The registration token is not a valid FCM registration token": often with no
		// field named. What we send besides is fixed, so this is about the token.
		if strings.Contains(strings.ToLower(e.Error.Message), "registration token") {
			return "INVALID_TOKEN"
		}
		for _, d := range e.Error.Details {
			for _, v := range d.Violations {
				if v.Field == "message.token" {
					return "INVALID_TOKEN"
				}
			}
		}
	}
	return code
}

// fcmGone: the token will never work again (the app is gone from the phone, or the token is
// another Firebase project's or malformed).
func fcmGone(reason string) bool {
	// Not a bare 404: a project that does not exist is no reason to drop every phone's token.
	switch reason {
	case "UNREGISTERED", "SENDER_ID_MISMATCH", "INVALID_TOKEN":
		return true
	}
	return false
}

// sealedText: the "e" of data checked by `sealed`.
func sealedText(data json.RawMessage) string {
	var d struct {
		E string `json:"e"`
	}
	json.Unmarshal(data, &d)
	return d.E
}

// validFCMToken: what an FCM registration token is made of, so it is safe in the JSON and the
// log never sees anything else.
func validFCMToken(t string) bool {
	if len(t) < 32 || len(t) > 1024 {
		return false
	}
	for _, c := range []byte(t) {
		if !('0' <= c && c <= '9' || 'a' <= c && c <= 'z' || 'A' <= c && c <= 'Z' || c == '-' || c == '_' || c == ':') {
			return false
		}
	}
	return true
}

// plainErr drops the URL from a client error.
func plainErr(err error) error {
	if ue, ok := errors.AsType[*url.Error](err); ok {
		return ue.Err
	}
	return err
}
