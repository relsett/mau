package main

// The gate next to each of our relays (`mau-push access`, relay/mau-relay-access.service).
// iroh-relay asks it about each device that connects (access.http, on gateAddr), and it asks
// our server (MAU_ACCESS_UPSTREAM): on this server the push server's accessAddr, on our other
// relays https://<first relay>/mau-push/v1/access with the secret we share
// (MAU_ACCESS_SECRET, "Authorization: Bearer"). iroh-relay can only ask and believe; the gate
// also remembers.
//
// What the server let in, it remembers for gateRemember. When the server cannot be asked (no
// answer within gateTimeout, an error, a wrong secret), a device it let in within that time gets
// in and any other is refused, unless the server's last word was that nothing is enforced
// (notes only: everyone gets in, as the server would say). A device let in within gateFresh is
// let in without asking again: a relay client that reconnects costs no round trip. A device the
// server refuses is forgotten at once. At most gateMost devices are remembered, the one let in
// least lately making way, and what it remembers is written to its StateDirectory now and then,
// so a restart while the server is away keeps it.

import (
	"bufio"
	"container/list"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

const (
	gateAddr     = "127.0.0.1:3352"
	gateRemember = 24 * time.Hour
	gateFresh    = 10 * time.Minute
	gateTimeout  = 3 * time.Second
	gateMost     = 100_000
	// Questions to the server at once; past it a question waits (within gateTimeout).
	gateInFlight = 64
	gateFile     = "access-cache"
	gateSaveEach = 5 * time.Minute
)

// gateCache: the devices the server let in, the one let in most lately first.
type gateCache struct {
	mu    sync.Mutex
	most  int
	order *list.List // of *gateEntry
	byID  map[string]*list.Element
	// The server's last word on enforcing (its enforcedHeader); true until it has said.
	enforced bool
	dirty    bool
}

type gateEntry struct {
	id string
	at int64 // unix: when the server last let it in
	// When it was last written down: `at` moving on by less than an hour is no reason to write.
	saved int64
}

func newGateCache(most int) *gateCache {
	return &gateCache{most: most, order: list.New(), byID: map[string]*list.Element{}, enforced: true}
}

// lookup: whether the server let id in within gateRemember, and within gateFresh.
func (c *gateCache) lookup(id string) (remembered, fresh bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	el := c.byID[id]
	if el == nil {
		return false, false
	}
	age := now().Unix() - el.Value.(*gateEntry).at
	return age < int64(gateRemember/time.Second), age < int64(gateFresh/time.Second)
}

// allowed notes that the server let id in now.
func (c *gateCache) allowed(id string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	t := now().Unix()
	if el := c.byID[id]; el != nil {
		e := el.Value.(*gateEntry)
		e.at = t
		if t-e.saved >= 3600 {
			c.dirty = true
		}
		c.order.MoveToFront(el)
		return
	}
	for c.order.Len() >= c.most {
		c.removeLocked(c.order.Back())
	}
	c.byID[id] = c.order.PushFront(&gateEntry{id: id, at: t})
	c.dirty = true
}

// refused forgets id: the server said no.
func (c *gateCache) refused(id string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if el := c.byID[id]; el != nil {
		c.removeLocked(el)
		c.dirty = true
	}
}

func (c *gateCache) removeLocked(el *list.Element) {
	delete(c.byID, el.Value.(*gateEntry).id)
	c.order.Remove(el)
}

func (c *gateCache) setEnforced(on bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.enforced != on {
		c.enforced = on
		c.dirty = true
	}
}

func (c *gateCache) isEnforced() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.enforced
}

func (c *gateCache) len() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.order.Len()
}

// save writes what is remembered (the enforcing word, then a device a line, least lately let
// in first), if anything changed, atomically.
func (c *gateCache) save(path string) error {
	c.mu.Lock()
	if !c.dirty {
		c.mu.Unlock()
		return nil
	}
	var b strings.Builder
	fmt.Fprintf(&b, "enforced %v\n", c.enforced)
	t := now().Unix()
	for el := c.order.Back(); el != nil; el = el.Prev() {
		e := el.Value.(*gateEntry)
		if t-e.at < int64(gateRemember/time.Second) {
			fmt.Fprintf(&b, "%s %d\n", e.id, e.at)
			e.saved = e.at
		}
	}
	c.dirty = false
	c.mu.Unlock()
	tmp := path + ".tmp"
	err := os.WriteFile(tmp, []byte(b.String()), 0o600)
	if err == nil {
		err = os.Rename(tmp, path)
	}
	if err != nil {
		c.mu.Lock()
		c.dirty = true
		c.mu.Unlock()
	}
	return err
}

// load reads what save wrote (none yet: nothing remembered, enforcing assumed). Lines it cannot
// read, and devices let in too long ago, are skipped.
func (c *gateCache) load(path string) error {
	f, err := os.Open(path)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	defer f.Close()
	c.mu.Lock()
	defer c.mu.Unlock()
	t := now().Unix()
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		a, b, ok := strings.Cut(sc.Text(), " ")
		if !ok {
			continue
		}
		if a == "enforced" {
			c.enforced = b != "false"
			continue
		}
		at, err := strconv.ParseInt(b, 10, 64)
		if err != nil || !validEndpointID(a) || t-at >= int64(gateRemember/time.Second) || at > t {
			continue
		}
		if el := c.byID[a]; el != nil {
			c.removeLocked(el)
		}
		for c.order.Len() >= c.most {
			c.removeLocked(c.order.Back())
		}
		c.byID[a] = c.order.PushFront(&gateEntry{id: a, at: at, saved: at})
	}
	return sc.Err()
}

// gate answers iroh-relay.
type gate struct {
	upstream string
	secret   string
	client   *http.Client
	cache    *gateCache
	slots    chan struct{}
	limit    limiter
}

func newGate(upstream, secret string, cache *gateCache) *gate {
	t := http.DefaultTransport.(*http.Transport).Clone()
	t.MaxIdleConnsPerHost = gateInFlight
	return &gate{upstream: upstream, secret: secret, cache: cache, slots: make(chan struct{}, gateInFlight),
		client: &http.Client{Transport: t, Timeout: gateTimeout}}
}

var errNoServer = errors.New("the server did not answer")

// ask puts the question to the server: true or false when it answered, errNoServer (wrapped)
// when it did not, or not as the server does (a wrong secret, a proxy's error page).
func (g *gate) ask(ctx context.Context, id string) (bool, error) {
	select {
	case g.slots <- struct{}{}:
		defer func() { <-g.slots }()
	case <-ctx.Done():
		return false, fmt.Errorf("%w: too many questions at once", errNoServer)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, g.upstream, nil)
	if err != nil {
		return false, err
	}
	req.Header.Set("X-Iroh-Endpoint-Id", id)
	if g.secret != "" {
		req.Header.Set("Authorization", "Bearer "+g.secret)
	}
	resp, err := g.client.Do(req)
	if err != nil {
		return false, fmt.Errorf("%w: %v", errNoServer, err)
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(io.LimitReader(resp.Body, 64))
	word := resp.Header.Get(enforcedHeader)
	if word == "" {
		// Not the server's answer (Caddy's, while the server is down; a wrong path).
		return false, fmt.Errorf("%w: %s", errNoServer, resp.Status)
	}
	g.cache.setEnforced(word == "1")
	switch {
	case resp.StatusCode == http.StatusOK && string(body) == "true":
		return true, nil
	case resp.StatusCode == http.StatusOK, resp.StatusCode == http.StatusForbidden, resp.StatusCode == http.StatusTooManyRequests:
		return false, nil
	default:
		return false, fmt.Errorf("%w: %s", errNoServer, resp.Status)
	}
}

func (g *gate) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path != accessPath || r.Method != http.MethodPost {
		http.Error(w, "false", http.StatusNotFound)
		return
	}
	id := strings.ToLower(r.Header.Get("X-Iroh-Endpoint-Id"))
	if !validEndpointID(id) {
		http.Error(w, "false", http.StatusBadRequest)
		return
	}
	remembered, fresh := g.cache.lookup(id)
	if fresh {
		w.Write([]byte("true"))
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), gateTimeout)
	defer cancel()
	ok, err := g.ask(ctx, id)
	switch {
	case err == nil && ok:
		g.cache.allowed(id)
		w.Write([]byte("true"))
	case err == nil:
		g.cache.refused(id)
		http.Error(w, "false", http.StatusForbidden)
	default:
		if g.limit.allow(limit{"gate-log", 1, time.Minute}) {
			log.Printf("access: %v; answering from what it said before (%d devices, enforced %v)", err, g.cache.len(), g.cache.isEnforced())
		}
		if remembered || !g.cache.isEnforced() {
			w.Write([]byte("true"))
			return
		}
		http.Error(w, "false", http.StatusServiceUnavailable)
	}
}

// runGate is `mau-push access`: the gate, configured from the environment.
func runGate() error {
	upstream := os.Getenv("MAU_ACCESS_UPSTREAM")
	u, err := url.Parse(upstream)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return fmt.Errorf("MAU_ACCESS_UPSTREAM: the server's access address (http://127.0.0.1:3351/access, or https://<relay>%s), not %q", remoteAccessPath, upstream)
	}
	secret := os.Getenv("MAU_ACCESS_SECRET")
	// The secret goes only over TLS, or to this server's loopback.
	if u.Scheme == "http" && u.Hostname() != "127.0.0.1" && u.Hostname() != "localhost" && u.Hostname() != "::1" {
		return errors.New("MAU_ACCESS_UPSTREAM: http:// only on this server (127.0.0.1)")
	}
	if u.Scheme == "https" && len(secret) < 32 {
		return errors.New("MAU_ACCESS_SECRET is missing or too short (another server is asked)")
	}
	cache := newGateCache(gateMost)
	var path string
	if dir := envOr("MAU_ACCESS_STATE", os.Getenv("STATE_DIRECTORY")); dir != "" {
		path = filepath.Join(dir, gateFile)
		if err := cache.load(path); err != nil {
			log.Printf("access: reading %s: %v", path, err)
		}
		go func() {
			for {
				time.Sleep(gateSaveEach)
				if err := cache.save(path); err != nil {
					log.Printf("access: saving: %v", err)
				}
			}
		}()
		// Stopped (a deploy, a reboot): what it learnt since the last save goes along.
		stop := make(chan os.Signal, 1)
		signal.Notify(stop, syscall.SIGTERM, os.Interrupt)
		go func() {
			<-stop
			if err := cache.save(path); err != nil {
				log.Printf("access: saving: %v", err)
			}
			os.Exit(0)
		}()
	}
	g := newGate(upstream, secret, cache)
	hs := &http.Server{
		Addr:              envOr("MAU_ACCESS_LISTEN", gateAddr),
		Handler:           g,
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       5 * time.Second,
		WriteTimeout:      2 * gateTimeout,
	}
	log.Printf("access gate on %s, asking %s, %d devices remembered", hs.Addr, u.Redacted(), cache.len())
	return hs.ListenAndServe()
}
