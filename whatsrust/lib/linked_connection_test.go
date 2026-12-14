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
	if dispatchSocketConnectionFeedback(&state, new(whatsmeow.Client), func() bool { return true }, true, emit) {
		t.Fatal("retired client confirmed")
	}
	if dispatchSocketConnectionFeedback(&state, client, func() bool { return false }, true, emit) {
		t.Fatal("dead socket confirmed")
	}
	if dispatchSocketConnectionFeedback(&state, client, func() bool { return true }, false, emit) {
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
		}, false, emit)
	}()
	<-observing
	accepted := dispatchSocketConnectionFeedback(&state, client, func() bool { return true }, true, emit)
	close(release)
	if !accepted || <-older {
		t.Fatal("older transport observation superseded confirmation")
	}
	if len(emitted) != 1 || <-emitted != EventTypeConnectionConfirmed {
		t.Fatal("expected only the fresh confirmation, independent of presence")
	}
}
