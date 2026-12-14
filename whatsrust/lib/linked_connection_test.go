package main

import (
	"context"
	"errors"
	"testing"
	"time"

	"go.mau.fi/whatsmeow"
)

func TestLinkedConnectionReturnsWhileDialIsStalledAndCancelsOnDisconnect(t *testing.T) {
	client := new(whatsmeow.Client)
	state := clientLifecycleState{client: client}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	started := make(chan context.Context, 1)
	if !state.startLinkedConnection(client, ctx, func(dialCtx context.Context) error {
		started <- dialCtx
		<-dialCtx.Done()
		return dialCtx.Err()
	}, func() { t.Error("delivered cancellation as a dial failure") }) {
		t.Fatal("linked dial did not start")
	}
	var dialCtx context.Context
	select {
	case dialCtx = <-started:
	case <-ctx.Done():
		t.Fatal("dial did not start in background")
	}
	if state.startLinkedConnection(client, ctx, func(context.Context) error {
		return errors.New("duplicate dial")
	}, func() { t.Error("duplicate dial completed") }) {
		t.Fatal("duplicate dial accepted")
	}
	state.pauseSavedAliasLookupFor(client)
	if !errors.Is(dialCtx.Err(), context.Canceled) {
		t.Fatalf("disconnect did not cancel pending dial: %v", dialCtx.Err())
	}
}

func TestSocketFeedbackRejectsCallbacksFromRetiredOrOlderTransport(t *testing.T) {
	client := new(whatsmeow.Client)
	state := clientLifecycleState{client: client}
	emitted := make(chan uint8, 3)
	emit := func(kind uint8) { emitted <- kind }
	if dispatchSocketConnectionFeedback(&state, new(whatsmeow.Client), func() bool { return true }, func() bool { return true }, true, emit) {
		t.Fatal("retired client confirmed")
	}
	if dispatchSocketConnectionFeedback(&state, client, func() bool { return false }, func() bool { return true }, true, emit) {
		t.Fatal("dead socket confirmed")
	}
	if dispatchSocketConnectionFeedback(&state, client, func() bool { return true }, nil, false, emit) {
		t.Fatal("stale offline state reported after reconnection")
	}
	observing := make(chan struct{})
	release := make(chan struct{})
	older := make(chan bool, 1)
	go func() {
		older <- dispatchSocketConnectionFeedback(&state, client, func() bool {
			close(observing)
			<-release
			return false
		}, nil, false, emit)
	}()
	<-observing
	accepted := dispatchSocketConnectionFeedback(&state, client, func() bool { return true }, func() bool { return true }, true, emit)
	close(release)
	if !accepted || <-older {
		t.Fatal("older transport observation superseded confirmation")
	}
	if len(emitted) != 1 || <-emitted != EventTypeConnectionConfirmed {
		t.Fatal("expected only the fresh confirmation, independent of presence")
	}
}

func TestSocketFeedbackRequiresFreshServerProofAfterSocketReplacement(t *testing.T) {
	client := new(whatsmeow.Client)
	state := clientLifecycleState{client: client}
	var events []uint8
	emit := func(kind uint8) { events = append(events, kind) }
	if !dispatchSocketConnectionFeedback(&state, client, func() bool { return false }, nil, false, emit) {
		t.Fatal("the loss of socket A was not reported")
	}
	// Socket B is up, but its cached client-wide login bit is from A. A late
	// Connected callback cannot claim B is authenticated without a live reply.
	up := func() bool { return true }
	if dispatchSocketConnectionFeedback(&state, client, up, func() bool { return false }, true, emit) {
		t.Fatal("late socket A callback confirmed unauthenticated socket B")
	}
	if !dispatchSocketConnectionFeedback(&state, client, up, func() bool { return true }, true, emit) {
		t.Fatal("did not report the fresh authenticated reply from B")
	}
	if dispatchSocketConnectionFeedback(&state, client, up, func() bool { return true }, false, emit) {
		t.Fatal("late loss callback cleared the confirmed replacement socket")
	}
	if !dispatchSocketConnectionFeedback(&state, client, up, func() bool { return false }, false, emit) {
		t.Fatal("a live transport without authentication hid the loss of the previous socket")
	}
	if len(events) != 3 || events[0] != EventTypeConnectionOffline || events[1] != EventTypeConnectionConfirmed || events[2] != EventTypeConnectionOffline {
		t.Fatalf("connection events = %v, want offline, confirmed, offline", events)
	}
}
