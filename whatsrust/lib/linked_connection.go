package main

import (
	"context"

	"go.mau.fi/whatsmeow"
)

// A linked session can start dialing without holding up the local inbox. Its
// context stays alive after a successful dial for the socket and auto-reconnect.
type linkedConnection struct {
	cancel      context.CancelFunc
	established bool
}

func (state *clientLifecycleState) startLinkedConnection(
	client *whatsmeow.Client,
	parent context.Context,
	dial func(context.Context) error,
	failed func(),
) bool {
	state.mu.Lock()
	defer state.mu.Unlock()
	if !state.allowsConnectedLocked(client) || state.linkedDial != nil {
		return false
	}
	ctx, cancel := context.WithCancel(parent)
	attempt := &linkedConnection{cancel: cancel}
	state.linkedDial = attempt
	go func() {
		err := dial(ctx)
		state.mu.Lock()
		defer state.mu.Unlock()
		if state.linkedDial != attempt || !state.allowsConnectedLocked(client) {
			return
		}
		if err != nil {
			state.cancelLinkedConnectionLocked()
			failed()
			return
		}
		// Transport setup returning is not authentication evidence.
		attempt.established = true
	}()
	return true
}

func (state *clientLifecycleState) cancelLinkedConnectionLocked() {
	if state.linkedDial != nil {
		state.linkedDial.cancel()
		state.linkedDial = nil
	}
}
