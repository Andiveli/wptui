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

func dispatchConnectionFamily(client *whatsmeow.Client) {
	confirmed := false
	if !dispatchConnectedIfCurrent(&lifecycleState, client, client.SendPresence, func() {
		// Presence may have been in flight while the transport disconnected.
		if client.IsLoggedIn() {
			dispatchConnectedEvent()
			confirmed = true
		}
	}, LOG_WARN) || !confirmed {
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
