package main

import "go.mau.fi/whatsmeow"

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
	state *clientLifecycleState, client *whatsmeow.Client, socketUp func() bool,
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

	if socketUp() != confirmed {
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

// Only the upstream authenticated event can confirm the connection. Presence
// is a separate capability (for example, it needs a push name).
func dispatchConnectionFamily(client *whatsmeow.Client) {
	up := func() bool { return client.IsConnected() && client.IsLoggedIn() }
	if !dispatchSocketConnectionFeedback(&lifecycleState, client, up, true, dispatchConnectionStatusEvent) {
		return
	}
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
