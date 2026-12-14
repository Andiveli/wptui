package main

import (
	"context"
	"time"

	"go.mau.fi/whatsmeow"
)

// Check before presence and again under the lifecycle lock immediately before
// the UI event: disconnect may happen while SendPresence is in flight.
func dispatchConnectedIfCurrent(
	state *clientLifecycleState,
	client *whatsmeow.Client,
	sendPresence sendPresenceFunc,
	connected connectedReadyFunc,
	warn presenceWarningFunc,
) bool {
	if !state.allowsConnectedFor(client) {
		return false
	}
	var delivered bool
	if !handleConnected(sendPresence, func() {
		delivered = state.dispatchConnectedFor(client, connected)
	}, warn) {
		return false
	}
	return delivered
}

func dispatchConnectionStatusFor(client *whatsmeow.Client, kind uint8) {
	// The same client lifecycle guard applies to all UI connection notifications.
	lifecycleState.dispatchConnectedFor(client, func() { dispatchConnectionStatusEvent(kind) })
}

// Recheck the transport before forwarding async socket callbacks. An old
// Connected on a dead socket and an old Disconnected after the socket has come
// back are not evidence about the current connection.
func dispatchSocketConnectionFeedback(
	state *clientLifecycleState, client *whatsmeow.Client, socketUp func() bool, confirm func() bool,
	confirmed bool, emit func(uint8),
) bool {
	state.mu.Lock()
	if !state.allowsConnectedLocked(client) {
		state.mu.Unlock()
		return false
	}
	state.socketFeedbackNext++
	version := state.socketFeedbackNext
	state.mu.Unlock()

	if confirmed {
		if !socketUp() || confirm == nil || !confirm() || !socketUp() {
			return false
		}
	} else if socketUp() && (confirm == nil || (confirm() && socketUp())) {
		// Treat a late loss notification as stale only if the replacement
		// socket can already complete an authenticated server request.
		return false
	}
	state.mu.Lock()
	defer state.mu.Unlock()
	if !state.allowsConnectedLocked(client) || version <= state.socketFeedbackSent {
		return false
	}
	state.socketFeedbackSent = version
	kind := uint8(EventTypeConnectionOffline)
	if confirmed {
		kind = EventTypeConnectionConfirmed
	}
	emit(kind)
	return true
}

// Connected has no socket identity and IsLoggedIn can outlive its socket. Require
// a fresh authenticated server response, not a cached setting or login flag.
// This read-only probe does not export the settings or depend on presence.
func confirmWhatsAppTransport(client *whatsmeow.Client) bool {
	ctx, cancel := context.WithTimeout(client.BackgroundEventCtx, 5*time.Second)
	defer cancel()
	_, err := client.TryFetchPrivacySettings(ctx, true)
	return err == nil
}

func dispatchConnectionFamily(client *whatsmeow.Client) {
	go dispatchSocketConnectionFeedback(&lifecycleState, client, client.IsConnected, func() bool {
		return confirmWhatsAppTransport(client)
	}, true, dispatchConnectionStatusEvent)
	if !dispatchConnectedIfCurrent(&lifecycleState, client, client.SendPresence, dispatchConnectedEvent, LOG_WARN) {
		return
	}
	if client.Store == nil || client.Store.Contacts == nil || client.Store.LIDs == nil {
		return
	}
	lifecycleState.startSavedAliasLookupFor(
		client,
		client.Store.Contacts.GetAllContacts,
		client.Store.LIDs,
		client.IsOnWhatsApp,
		dispatchContactAliasesUpdatedEvent,
	)
}
