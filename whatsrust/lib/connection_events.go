package main

/*
#include <stdint.h>
#include <stdlib.h>

typedef struct {
    uint8_t status;
} LogoutResultEvent;

typedef struct {
    uint8_t kind;
    void* data;
} Event;

typedef void (*EventCallback)(const Event*, void*);
typedef struct {
    EventCallback callback;
    void* user_data;
} EventHandler;

static void callConnectionEventCallback(EventHandler hdl, const Event* event) {
    hdl.callback(event, hdl.user_data);
}
*/
import "C"

import "unsafe"

func dispatchConnectedEvent() {
	if eventHandler.callback == nil {
		return
	}
	C.callConnectionEventCallback(eventHandler, &C.Event{
		kind: C.uint8_t(EventTypeConnected),
		data: nil,
	})
}

// Connection state is payload-free: upstream reasons and session data stay in Go.
func dispatchConnectionStatusEvent(kind uint8) {
	if eventHandler.callback == nil {
		return
	}
	C.callConnectionEventCallback(eventHandler, &C.Event{
		kind: C.uint8_t(kind),
		data: nil,
	})
}

// A confirmed mapping only signals Rust to read local contacts; no PN/LID
// or display name crosses the event payload boundary.
func dispatchContactAliasesUpdatedEvent() {
	if eventHandler.callback == nil {
		return
	}
	C.callConnectionEventCallback(eventHandler, &C.Event{
		kind: C.uint8_t(EventTypeContactAliasesUpdated),
		data: nil,
	})
}

func emitLogoutResult(status uint8) {
	if eventHandler.callback == nil {
		return
	}
	payload := (*C.LogoutResultEvent)(C.malloc(C.sizeof_LogoutResultEvent))
	if payload == nil {
		return
	}
	payload.status = C.uint8_t(status)
	C.callConnectionEventCallback(eventHandler, &C.Event{
		kind: C.uint8_t(EventTypeLogoutResult),
		data: unsafe.Pointer(payload),
	})
	C.free(unsafe.Pointer(payload))
}
