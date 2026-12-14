package main

import (
	"os"
	"strings"
	"testing"
)

func TestConnectionEventDispatchKeepsCallbackGuardAndKinds(t *testing.T) {
	source, err := os.ReadFile("connection_events.go")
	if err != nil {
		t.Fatal(err)
	}
	body := string(source)
	for _, expected := range []string{
		"func dispatchConnectedEvent()",
		"if eventHandler.callback == nil",
		"kind: C.uint8_t(EventTypeConnected)",
		"func dispatchConnectionStatusEvent(kind uint8)",
		"kind: C.uint8_t(kind)",
		"func emitLogoutResult(status uint8)",
		"kind: C.uint8_t(EventTypeLogoutResult)",
		"C.free(unsafe.Pointer(payload))",
	} {
		if !strings.Contains(body, expected) {
			t.Fatalf("connection event conversion missing %q", expected)
		}
	}
}

func TestConnectionEventDispatchLeavesMainHandlerAsRouter(t *testing.T) {
	source, err := os.ReadFile("event_connection_wiring.go")
	if err != nil {
		t.Fatal(err)
	}
	body := string(source)
	for _, expected := range []string{
		"go dispatchSocketConnectionFeedback(&lifecycleState, client, client.IsConnected, func() bool {",
		"return confirmWhatsAppTransport(client)",
		"client.TryFetchPrivacySettings(ctx, true)",
		"dispatchConnectedIfCurrent(&lifecycleState, client, client.SendPresence, dispatchConnectedEvent, LOG_WARN)",
		"handleConnected(sendPresence, func()",
		"state.dispatchConnectedFor(client, connected)",
	} {
		if !strings.Contains(body, expected) {
			t.Fatalf("connection family does not delegate through guarded Connected event: missing %q", expected)
		}
	}
	if strings.Contains(body, "func emitLogoutResult(status uint8)") {
		t.Fatal("logout result conversion remains in event wiring")
	}
}
