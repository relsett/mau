package main

import (
	"cmp"
	"container/heap"
	"encoding/json"
	"errors"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"sync"
	"time"
)

// store is what the server remembers: the Macs it knows (by key), the broadcast channels and
// whose they are, kept in state.json; and the nonces of recent signed requests, in memory
// only (they matter for clockSkew).
type store struct {
	path string

	mu    sync.Mutex
	data  stateFile
	dirty bool
	// The channels each Mac owns (ids), so that counting them does not walk every channel.
	byMac map[string]map[string]bool
	// One save at a time: two writing the same file could leave the older one last.
	saveMu sync.Mutex

	nonces nonceStore
	// When a sweep for room last found nothing to forget (unix; roomLocked).
	sweptEmptyAt int64
}

type stateFile struct {
	// Macs by hex key: when first and last seen (unix).
	Macs map[string]*macInfo `json:"macs"`
	// Broadcast channels by id.
	Channels map[string]*channelInfo `json:"channels"`
	// Devices that connected to our relay, by hex endpoint id (license.go).
	Endpoints map[string]*endpointInfo `json:"endpoints,omitempty"`
	// Lifetime licenses by the App Store's original transaction id, RuStore's invoice id after
	// rustorePrefix, or a grant's id.
	Licenses map[string]*licenseInfo `json:"licenses,omitempty"`
	// Refunded purchases (original transaction id → unix time of the refund), kept for good:
	// the purchase's transaction from before the refund, sent again, must not bring the license
	// back.
	Revoked map[string]int64 `json:"revoked,omitempty"`
}

type endpointInfo struct {
	// First connection to the relay (unix; 0: none yet), and the last one, or when it came
	// under its license if later.
	First int64 `json:"first,omitempty"`
	Last  int64 `json:"last,omitempty"`
	// The license it is under, if any.
	License string `json:"license,omitempty"`
}

type licenseInfo struct {
	Product string `json:"product"`
	// The App Store's "Production" or "Sandbox", rustoreEnv or rustoreSandboxEnv, or grantEnv
	// for one the owner gave.
	Env       string   `json:"env"`
	Purchased int64    `json:"purchased"` // unix
	Endpoints []string `json:"endpoints"`
	// When it ends (unix); 0: never. A sandbox purchase's ends.
	Until int64 `json:"until,omitempty"`
}

type macInfo struct {
	First int64 `json:"first"`
	Last  int64 `json:"last"`
}

type channelInfo struct {
	// The Mac that made (or took over) it; "" for one from before we kept track, used by
	// hosts with the shared token.
	Mac     string `json:"mac,omitempty"`
	Env     string `json:"env"`
	Created int64  `json:"created"`
	Used    int64  `json:"used"`
	// The app (APNs topic) it was made for; "" for one from before we kept it.
	Topic string `json:"topic,omitempty"`
}

func newStore(path string) *store {
	return &store{path: path, data: stateFile{Macs: map[string]*macInfo{}, Channels: map[string]*channelInfo{},
		Endpoints: map[string]*endpointInfo{}, Licenses: map[string]*licenseInfo{}, Revoked: map[string]int64{}},
		byMac: map[string]map[string]bool{}}
}

// loadState reads state.json (none yet is a fresh start).
func loadState(path string) (*store, error) {
	st := newStore(path)
	b, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return st, os.MkdirAll(filepath.Dir(path), 0o700)
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(b, &st.data); err != nil {
		return nil, err
	}
	if st.data.Macs == nil {
		st.data.Macs = map[string]*macInfo{}
	}
	if st.data.Channels == nil {
		st.data.Channels = map[string]*channelInfo{}
	}
	if st.data.Endpoints == nil {
		st.data.Endpoints = map[string]*endpointInfo{}
	}
	if st.data.Licenses == nil {
		st.data.Licenses = map[string]*licenseInfo{}
	}
	if st.data.Revoked == nil {
		st.data.Revoked = map[string]int64{}
	}
	for id, c := range st.data.Channels {
		st.indexLocked(id, c.Mac)
	}
	return st, nil
}

// snapshotLocked copies what state.json holds, so that it can be written out without the lock
// (with every device noted that takes a while, and every request waits for the lock).
func (st *store) snapshotLocked() stateFile {
	d := stateFile{
		Macs:      make(map[string]*macInfo, len(st.data.Macs)),
		Channels:  make(map[string]*channelInfo, len(st.data.Channels)),
		Endpoints: make(map[string]*endpointInfo, len(st.data.Endpoints)),
		Licenses:  make(map[string]*licenseInfo, len(st.data.Licenses)),
		Revoked:   make(map[string]int64, len(st.data.Revoked)),
	}
	for k, v := range st.data.Macs {
		c := *v
		d.Macs[k] = &c
	}
	for k, v := range st.data.Channels {
		c := *v
		d.Channels[k] = &c
	}
	for k, v := range st.data.Endpoints {
		c := *v
		d.Endpoints[k] = &c
	}
	for k, v := range st.data.Licenses {
		c := *v
		c.Endpoints = slices.Clone(v.Endpoints)
		d.Licenses[k] = &c
	}
	for k, v := range st.data.Revoked {
		d.Revoked[k] = v
	}
	return d
}

// save writes state.json atomically, if anything changed.
func (st *store) save() {
	st.saveMu.Lock()
	defer st.saveMu.Unlock()
	st.mu.Lock()
	if !st.dirty || st.path == "" {
		st.mu.Unlock()
		return
	}
	snap := st.snapshotLocked()
	st.dirty = false
	st.mu.Unlock()
	b, err := json.Marshal(snap)
	if err == nil {
		tmp := st.path + ".tmp"
		if err = os.WriteFile(tmp, b, 0o600); err == nil {
			err = os.Rename(tmp, st.path)
		}
	}
	if err != nil {
		log.Printf("saving state: %v", err)
		st.mu.Lock()
		st.dirty = true
		st.mu.Unlock()
	}
}

func (st *store) saveLoop() {
	for {
		time.Sleep(10 * time.Second)
		st.save()
	}
}

type nonceResult int

const (
	nonceNew nonceResult = iota
	nonceSeen
	// The key has as many nonces as it may: it sends faster than any Mac does.
	nonceKeyFull
)

// nonceStore keeps the nonces of recent signed requests until their time leaves the window,
// with a heap by expiry so that dropping the expired ones, or the oldest when full, costs no
// walk over all of them.
type nonceStore struct {
	mu     sync.Mutex
	exp    map[string]int64 // key|nonce → unix expiry
	perKey map[string]int
	byExp  nonceHeap
}

type nonceEntry struct {
	id, key string
	exp     int64
}

type nonceHeap []nonceEntry

func (h nonceHeap) Len() int           { return len(h) }
func (h nonceHeap) Less(i, j int) bool { return h[i].exp < h[j].exp }
func (h nonceHeap) Swap(i, j int)      { h[i], h[j] = h[j], h[i] }
func (h *nonceHeap) Push(x any)        { *h = append(*h, x.(nonceEntry)) }
func (h *nonceHeap) Pop() any {
	old := *h
	x := old[len(old)-1]
	*h = old[:len(old)-1]
	return x
}

func (n *nonceStore) dropOldest() {
	e := heap.Pop(&n.byExp).(nonceEntry)
	delete(n.exp, e.id)
	if n.perKey[e.key]--; n.perKey[e.key] <= 0 {
		delete(n.perKey, e.key)
	}
}

// seenNonce: the nonce is one we keep (a replay), changing nothing.
func (st *store) seenNonce(key, nonce string) bool {
	n := &st.nonces
	n.mu.Lock()
	defer n.mu.Unlock()
	exp, ok := n.exp[key+"|"+nonce]
	return ok && exp >= now().Unix()
}

// useNonce remembers a signed request's nonce until `until` (when its time leaves the window);
// a nonce seen before is a replay. When the store is full the nonce that leaves the window
// first makes way: a flood of signed requests must not lock every Mac out. (That nonce could
// then be replayed within its window, by someone who captured the request despite TLS, and
// only after the per-key and per-address limits let enough others through to fill the store.)
func (st *store) useNonce(key, nonce string, until time.Time) nonceResult {
	n := &st.nonces
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.exp == nil {
		n.exp, n.perKey = map[string]int64{}, map[string]int{}
	}
	t := now().Unix()
	for len(n.byExp) > 0 && n.byExp[0].exp < t {
		n.dropOldest()
	}
	id := key + "|" + nonce
	if _, ok := n.exp[id]; ok {
		return nonceSeen
	}
	if n.perKey[key] >= maxNoncesPerKey {
		return nonceKeyFull
	}
	for len(n.byExp) >= maxNonces {
		n.dropOldest()
	}
	n.exp[id] = until.Unix()
	n.perKey[key]++
	heap.Push(&n.byExp, nonceEntry{id: id, key: key, exp: until.Unix()})
	return nonceNew
}

func (st *store) knownMac(mac string) bool {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.data.Macs[mac] != nil
}

// sawMac notes a Mac's request (written down at most hourly per Mac once known).
func (st *store) sawMac(mac string) {
	st.mu.Lock()
	defer st.mu.Unlock()
	t := now().Unix()
	m := st.data.Macs[mac]
	if m == nil {
		st.data.Macs[mac] = &macInfo{First: t, Last: t}
		st.dirty = true
	} else if t-m.Last >= 3600 {
		m.Last = t
		st.dirty = true
	}
}

// forgetMacs drops Macs last seen before `before`; returns how many.
func (st *store) forgetMacs(before time.Time) int {
	st.mu.Lock()
	defer st.mu.Unlock()
	n := 0
	for k, m := range st.data.Macs {
		if m.Last < before.Unix() {
			delete(st.data.Macs, k)
			n++
		}
	}
	if n > 0 {
		st.dirty = true
	}
	return n
}

// indexLocked and unindexLocked keep byMac in step with the channels' owners.
func (st *store) indexLocked(id, mac string) {
	if mac == "" {
		return
	}
	if st.byMac[mac] == nil {
		st.byMac[mac] = map[string]bool{}
	}
	st.byMac[mac][id] = true
}

func (st *store) unindexLocked(id, mac string) {
	if ids := st.byMac[mac]; ids != nil {
		delete(ids, id)
		if len(ids) == 0 {
			delete(st.byMac, mac)
		}
	}
}

func (st *store) putChannelLocked(id string, c *channelInfo) {
	if old := st.data.Channels[id]; old != nil {
		st.unindexLocked(id, old.Mac)
	}
	st.data.Channels[id] = c
	st.indexLocked(id, c.Mac)
}

func (st *store) deleteChannelLocked(id string) {
	if c := st.data.Channels[id]; c != nil {
		st.unindexLocked(id, c.Mac)
		delete(st.data.Channels, id)
	}
}

// count: how many channels the Mac has in env (needs st.mu).
func (st *store) count(mac, env string) int {
	n := 0
	for id := range st.byMac[mac] {
		if c := st.data.Channels[id]; c != nil && c.Env == env {
			n++
		}
	}
	return n
}

// canBroadcast says whether `mac` ("" = a host with the shared token) may broadcast on the
// channel, changing nothing: what a request is checked against before it passes the rate
// limits (mayBroadcast then notes the use).
func (st *store) canBroadcast(id, env, mac string) bool {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.broadcastLocked(id, env, mac, false)
}

// mayBroadcast says whether `mac` may broadcast on the channel, and notes the use. A Mac's own
// channels are its alone. One from before we kept track (adopted from Apple's list) goes to
// the first Mac that uses it (it made it, with the shared token), if it has room; hosts with
// the shared token keep using such ones. A channel we don't know is nobody's to use: hosts
// with the shared token could otherwise fill state.json with made-up ones.
func (st *store) mayBroadcast(id, env, mac string) bool {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.broadcastLocked(id, env, mac, true)
}

func (st *store) broadcastLocked(id, env, mac string, note bool) bool {
	c := st.data.Channels[id]
	switch {
	case c == nil || c.Env != env:
		return false
	case c.Mac == mac:
	case c.Mac != "":
		return false
	case st.count(mac, env) >= channelsPerMac:
		return false
	case note:
		c.Mac = mac
		st.indexLocked(id, mac)
		st.dirty = true
	}
	if t := now().Unix(); note && c.Used != t {
		c.Used = t
		st.dirty = true
	}
	return true
}

// overCap: the Mac's channels in env beyond the newest `keep`, least recently used first.
func (st *store) overCap(mac, env string, keep int) []string {
	st.mu.Lock()
	defer st.mu.Unlock()
	var mine []string
	for id := range st.byMac[mac] {
		if c := st.data.Channels[id]; c != nil && c.Env == env {
			mine = append(mine, id)
		}
	}
	sort.Slice(mine, func(i, j int) bool { return st.data.Channels[mine[i]].Used < st.data.Channels[mine[j]].Used })
	if len(mine) <= keep {
		return nil
	}
	return mine[:len(mine)-keep]
}

func (st *store) addChannel(id, env, mac, topic string) {
	st.mu.Lock()
	t := now().Unix()
	st.putChannelLocked(id, &channelInfo{Mac: mac, Env: env, Created: t, Used: t, Topic: topic})
	st.dirty = true
	st.mu.Unlock()
	st.save() // a channel lost to a restart would never be deleted
}

func (st *store) dropChannel(id string) {
	st.mu.Lock()
	defer st.mu.Unlock()
	if st.data.Channels[id] != nil {
		st.deleteChannelLocked(id)
		st.dirty = true
	}
}

func (st *store) owner(id string) (string, bool) {
	st.mu.Lock()
	defer st.mu.Unlock()
	c := st.data.Channels[id]
	if c == nil {
		return "", false
	}
	return c.Mac, true
}

// adopt notes channels Apple has that we did not know of, as unused from now on; returns how many.
func (st *store) adopt(ids []string, env, topic string) int {
	st.mu.Lock()
	defer st.mu.Unlock()
	t, n := now().Unix(), 0
	for _, id := range ids {
		if st.data.Channels[id] == nil {
			st.data.Channels[id] = &channelInfo{Env: env, Created: t, Used: t, Topic: topic}
			n++
		}
	}
	if n > 0 {
		st.dirty = true
	}
	return n
}

// idleChannels: id → env of the channels last used before `before`.
func (st *store) idleChannels(before time.Time) map[string]string {
	st.mu.Lock()
	defer st.mu.Unlock()
	out := map[string]string{}
	for id, c := range st.data.Channels {
		if c.Used < before.Unix() {
			out[id] = c.Env
		}
	}
	return out
}

func (st *store) knownEndpoint(id string) bool {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.data.Endpoints[id] != nil
}

// admit notes a device connecting to the relay (its first time starts its trial) and says
// whether it may: under a license, or within `trial` of its first connection. A device we
// don't know yet is noted only if `add` (see newEndpointsMinute) and there is room (see
// maxEndpoints); one that is not noted may not (noted false): its trial would never start.
func (st *store) admit(id string, trial time.Duration, add bool) (ok, noted bool) {
	st.mu.Lock()
	defer st.mu.Unlock()
	t := now().Unix()
	e := st.data.Endpoints[id]
	if e == nil {
		if !add || !st.roomLocked(t, trial) {
			return false, false
		}
		e = &endpointInfo{}
		st.data.Endpoints[id] = e
	}
	if e.First == 0 {
		e.First, e.Last = t, t
		st.dirty = true
	} else if t-e.Last >= 3600 {
		e.Last = t
		st.dirty = true
	}
	return st.licensedLocked(e) || t < e.First+int64(trial/time.Second), true
}

// note makes a device known before it reaches the relay (see notedPerAddressHour). Its trial
// starts at its first connection, as ever.
func (st *store) note(id string, trial time.Duration) {
	st.mu.Lock()
	defer st.mu.Unlock()
	t := now().Unix()
	if st.data.Endpoints[id] == nil && st.roomLocked(t, trial) {
		st.data.Endpoints[id] = &endpointInfo{Last: t}
		st.dirty = true
	}
}

// roomLocked says whether one more device fits under maxEndpoints. When the store is full it
// forgets up to sweepBatch devices without a license that are past their trial or have not
// started it, those seen least lately first: a flood's made-up keys connect once (or now and
// then to stay), while a real device past its trial that still tries is seen every hour and is
// forgotten last (forgotten, it would get a new trial). A sweep walks every device under the
// lock, so one that finds nothing is not tried again for an hour; in between, a full store
// takes no one new.
func (st *store) roomLocked(t int64, trial time.Duration) bool {
	if len(st.data.Endpoints) < maxEndpoints {
		return true
	}
	if t-st.sweptEmptyAt < 3600 {
		return false
	}
	type idle struct {
		id   string
		last int64
	}
	var old []idle
	ended := t - int64(trial/time.Second)
	for id, e := range st.data.Endpoints {
		if (e.First == 0 || e.First <= ended) && !st.licensedLocked(e) {
			old = append(old, idle{id, e.Last})
		}
	}
	if len(old) == 0 {
		st.sweptEmptyAt = t
		return false
	}
	slices.SortFunc(old, func(a, b idle) int { return cmp.Compare(a.last, b.last) })
	for _, o := range old[:min(len(old), max(sweepBatch, 1))] {
		if lic := st.data.Licenses[st.data.Endpoints[o.id].License]; lic != nil {
			lic.Endpoints = slices.DeleteFunc(lic.Endpoints, func(x string) bool { return x == o.id })
		}
		delete(st.data.Endpoints, o.id)
	}
	st.dirty = true
	log.Printf("relay devices full: forgot %d seen least lately", min(len(old), max(sweepBatch, 1)))
	return true
}

func (st *store) licensedLocked(e *endpointInfo) bool {
	if e == nil || e.License == "" {
		return false
	}
	lic := st.data.Licenses[e.License]
	return lic != nil && (lic.Until == 0 || now().Unix() < lic.Until)
}

// standing: whether the device is licensed, when its trial ends (0: it has not used the
// relay yet), and when its license ends (0: never, or none).
func (st *store) standing(id string, trial time.Duration) (bool, int64, int64) {
	st.mu.Lock()
	defer st.mu.Unlock()
	e := st.data.Endpoints[id]
	if e == nil {
		return false, 0, 0
	}
	ends := int64(0)
	if e.First != 0 {
		ends = e.First + int64(trial/time.Second)
	}
	if !st.licensedLocked(e) {
		return false, ends, 0
	}
	return true, ends, st.data.Licenses[e.License].Until
}

// licenseOf: the license a device is under, or "".
func (st *store) licenseOf(id string) string {
	st.mu.Lock()
	defer st.mu.Unlock()
	if e := st.data.Endpoints[id]; st.licensedLocked(e) {
		return e.License
	}
	return ""
}

// hasLicense: whether the store has license id (a purchase, a grant), held or ended.
func (st *store) hasLicense(id string) bool {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.data.Licenses[id] != nil
}

// holds: whether license id is there and has not ended.
func (st *store) holds(id string) bool {
	st.mu.Lock()
	defer st.mu.Unlock()
	lic := st.data.Licenses[id]
	return lic != nil && (lic.Until == 0 || now().Unix() < lic.Until)
}

// addLicense keeps a verified purchase (once; later ones of the same purchase change nothing).
// One from a sandbox (Apple's, RuStore's) lasts `sandbox` from its purchase.
func (st *store) addLicense(id string, tx *storeTransaction, sandbox time.Duration) {
	st.mu.Lock()
	defer st.mu.Unlock()
	if st.data.Licenses[id] != nil || st.data.Revoked[id] != 0 {
		return
	}
	lic := &licenseInfo{Product: tx.ProductID, Env: tx.Environment, Purchased: tx.PurchaseDate / 1000, Endpoints: []string{}}
	if tx.Environment != "Production" && tx.Environment != rustoreEnv {
		lic.Until = lic.Purchased + int64(sandbox/time.Second)
	}
	st.data.Licenses[id] = lic
	st.dirty = true
}

// revoked: when the purchase was refunded (unix), 0 if it was not.
func (st *store) revoked(id string) int64 {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.data.Revoked[id]
}

// unrevoke: Apple took the refund back.
func (st *store) unrevoke(id string) {
	st.mu.Lock()
	defer st.mu.Unlock()
	delete(st.data.Revoked, id)
	st.dirty = true
}

// revoke ends a license refunded at `at` (unix): its devices leave it, and the purchase is
// noted so that its earlier transactions never license anything again. Returns how many
// devices left.
func (st *store) revoke(id string, at int64) int {
	st.mu.Lock()
	defer st.mu.Unlock()
	if st.data.Revoked[id] == 0 {
		st.data.Revoked[id] = max(at, 1)
		st.dirty = true
	}
	lic := st.data.Licenses[id]
	if lic == nil {
		return 0
	}
	for _, d := range lic.Endpoints {
		if e := st.data.Endpoints[d]; e != nil && e.License == id {
			e.License = ""
		}
	}
	delete(st.data.Licenses, id)
	st.dirty = true
	return len(lic.Endpoints)
}

var errLicenseFull = errors.New("license covers its most devices")

// bind puts devices under a license, up to max of them. A device under another license that
// still holds stays there. When the license is full, the device it saw least lately makes way
// if not seen for `idle`. Returns how many were added, and errLicenseFull if some did not fit.
func (st *store) bind(license string, ids []string, most int, idle time.Duration) (int, error) {
	st.mu.Lock()
	defer st.mu.Unlock()
	lic := st.data.Licenses[license]
	if lic == nil {
		return 0, errors.New("no such license")
	}
	added := 0
	var full error
	for _, id := range ids {
		e := st.data.Endpoints[id]
		if e != nil && (e.License == license || st.licensedLocked(e)) {
			continue
		}
		if len(lic.Endpoints) >= most && !st.freeSlotLocked(lic, idle) {
			full = errLicenseFull
			continue
		}
		if e == nil {
			e = &endpointInfo{}
			st.data.Endpoints[id] = e
		}
		if old := st.data.Licenses[e.License]; old != nil {
			old.Endpoints = slices.DeleteFunc(old.Endpoints, func(x string) bool { return x == id })
		}
		e.License = license
		e.Last = max(e.Last, now().Unix())
		lic.Endpoints = append(lic.Endpoints, id)
		added++
		st.dirty = true
	}
	return added, full
}

// release takes a device off its license (its place is free again) and returns the license, or
// "" if it was under none. The device itself stays known, its trial where it was.
func (st *store) release(id string) string {
	st.mu.Lock()
	defer st.mu.Unlock()
	e := st.data.Endpoints[id]
	if e == nil || e.License == "" {
		return ""
	}
	license := e.License
	if lic := st.data.Licenses[license]; lic != nil {
		lic.Endpoints = slices.DeleteFunc(lic.Endpoints, func(x string) bool { return x == id })
	}
	e.License = ""
	st.dirty = true
	return license
}

// freeSlotLocked takes the device seen least lately off lic, if it was not seen for idle.
func (st *store) freeSlotLocked(lic *licenseInfo, idle time.Duration) bool {
	oldest, at := -1, now().Unix()-int64(idle/time.Second)
	for i, id := range lic.Endpoints {
		last := int64(0)
		if e := st.data.Endpoints[id]; e != nil {
			last = e.Last
		}
		if last < at {
			oldest, at = i, last
		}
	}
	if oldest < 0 {
		return false
	}
	if e := st.data.Endpoints[lic.Endpoints[oldest]]; e != nil {
		e.License = ""
	}
	lic.Endpoints = slices.Delete(lic.Endpoints, oldest, oldest+1)
	return true
}

// forgetEndpoints drops devices without a license last seen before `before`, and takes off
// their license devices last seen before `licensedBefore` (their place is free again); returns
// how many devices went.
func (st *store) forgetEndpoints(before, licensedBefore time.Time) int {
	st.mu.Lock()
	defer st.mu.Unlock()
	n := 0
	for id, e := range st.data.Endpoints {
		if st.licensedLocked(e) {
			if e.Last >= licensedBefore.Unix() {
				continue
			}
			if lic := st.data.Licenses[e.License]; lic != nil {
				lic.Endpoints = slices.DeleteFunc(lic.Endpoints, func(x string) bool { return x == id })
			}
		} else if e.Last >= before.Unix() {
			continue
		}
		delete(st.data.Endpoints, id)
		n++
	}
	if n > 0 {
		st.dirty = true
	}
	return n
}

// forgetOtherApps drops the channels made for another app (the topic before Mau's bundle ID
// changed, or not noted): this app can neither use nor delete them. Returns how many.
func (st *store) forgetOtherApps(topic string) int {
	st.mu.Lock()
	defer st.mu.Unlock()
	n := 0
	for id, c := range st.data.Channels {
		if c.Topic != topic {
			st.deleteChannelLocked(id)
			n++
		}
	}
	if n > 0 {
		st.dirty = true
	}
	return n
}

// A license the owner gave by hand (admin.go), not bought: its id is grantPrefix and random hex.
const (
	grantEnv    = "Grant"
	grantPrefix = "grant-"
)

var errPurchased = errors.New("licensed by a purchase: nothing to grant")

// grant licenses device id until `until` (unix; 0: for good), with the group it grows into. A
// device under a grant has that grant's end changed (an ended one comes back, with its group);
// one under a purchase that holds is left as it is (errPurchased). Unknown, the device is noted
// (its trial would start at its first connection; licensed, it needs none). `newID` makes the
// new grant's id. Returns the grant's id.
func (st *store) grant(id string, until int64, newID func() string) (string, error) {
	st.mu.Lock()
	defer st.mu.Unlock()
	e := st.data.Endpoints[id]
	if e != nil {
		if lic := st.data.Licenses[e.License]; lic != nil && lic.Env == grantEnv {
			lic.Until = until
			st.dirty = true
			return e.License, nil
		}
		if st.licensedLocked(e) {
			return e.License, errPurchased
		}
	}
	if e == nil {
		if !st.roomLocked(now().Unix(), trialLength) {
			return "", errors.New("the store is full")
		}
		e = &endpointInfo{Last: now().Unix()}
		st.data.Endpoints[id] = e
	}
	if old := st.data.Licenses[e.License]; old != nil {
		old.Endpoints = slices.DeleteFunc(old.Endpoints, func(x string) bool { return x == id })
	}
	license := newID()
	st.data.Licenses[license] = &licenseInfo{Product: "grant", Env: grantEnv, Purchased: now().Unix(), Until: until, Endpoints: []string{id}}
	e.License = license
	st.dirty = true
	return license, nil
}

// revokeGrant ends the grant `which` names (its id, or one of its devices): every device leaves
// it, their trials where they were. A purchase is not the owner's to end here (Apple's refund
// does that). Returns the grant and how many devices left.
func (st *store) revokeGrant(which string) (string, int, error) {
	st.mu.Lock()
	defer st.mu.Unlock()
	license := which
	if e := st.data.Endpoints[which]; e != nil {
		license = e.License
	}
	lic := st.data.Licenses[license]
	switch {
	case lic == nil:
		return "", 0, errors.New("no license there")
	case lic.Env != grantEnv:
		return license, 0, errors.New("licensed by a purchase, not a grant")
	}
	for _, d := range lic.Endpoints {
		if e := st.data.Endpoints[d]; e != nil && e.License == license {
			e.License = ""
		}
	}
	delete(st.data.Licenses, license)
	st.dirty = true
	return license, len(lic.Endpoints), nil
}

// licenseView is one license as the owner's list shows it.
type licenseView struct {
	ID      string
	Env     string
	Since   int64
	Until   int64
	Holds   bool
	Devices []deviceView
}

type deviceView struct {
	ID          string
	First, Last int64
}

// licenses lists the licenses, grants first then purchases, each by when it began; with `only`
// (a device or a license id) just the one it names.
func (st *store) licenses(only string) []licenseView {
	st.mu.Lock()
	defer st.mu.Unlock()
	if e := st.data.Endpoints[only]; e != nil {
		only = e.License
		if only == "" {
			return nil
		}
	}
	var out []licenseView
	for id, lic := range st.data.Licenses {
		if only != "" && id != only {
			continue
		}
		v := licenseView{ID: id, Env: lic.Env, Since: lic.Purchased, Until: lic.Until, Holds: lic.Until == 0 || now().Unix() < lic.Until}
		for _, d := range lic.Endpoints {
			dv := deviceView{ID: d}
			if e := st.data.Endpoints[d]; e != nil {
				dv.First, dv.Last = e.First, e.Last
			}
			v.Devices = append(v.Devices, dv)
		}
		out = append(out, v)
	}
	slices.SortFunc(out, func(a, b licenseView) int {
		if ga, gb := a.Env == grantEnv, b.Env == grantEnv; ga != gb {
			if ga {
				return -1
			}
			return 1
		}
		return cmp.Or(cmp.Compare(a.Since, b.Since), cmp.Compare(a.ID, b.ID))
	})
	return out
}

// device: what the store has of one device, for the owner (known false: nothing).
func (st *store) device(id string) (e endpointInfo, known bool) {
	st.mu.Lock()
	defer st.mu.Unlock()
	if d := st.data.Endpoints[id]; d != nil {
		return *d, true
	}
	return endpointInfo{}, false
}
