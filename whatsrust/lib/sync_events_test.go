package main

import (
	"os"
	"strings"
	"testing"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/appstate"
	"go.mau.fi/whatsmeow/proto/waCommon"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waHistorySync"
	"go.mau.fi/whatsmeow/proto/waWeb"
	"go.mau.fi/whatsmeow/store"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
	"google.golang.org/protobuf/proto"
)

func TestAppStateSyncCompleteOnlyAcceptsRegularPatch(t *testing.T) {
	cases := []struct {
		caseName  string
		patchName appstate.WAPatchName
		want      bool
	}{
		{caseName: "regular", patchName: appstate.WAPatchRegular, want: true},
		{caseName: "regular low", patchName: appstate.WAPatchRegularLow, want: false},
		{caseName: "critical", patchName: appstate.WAPatchCriticalBlock, want: false},
	}
	for _, tc := range cases {
		t.Run(tc.caseName, func(t *testing.T) {
			if got := appStateSyncComplete(&events.AppStateSyncComplete{Name: tc.patchName}); got != tc.want {
				t.Fatalf("appStateSyncComplete() = %v, want %v", got, tc.want)
			}
		})
	}
	if appStateSyncComplete(nil) {
		t.Fatal("nil app-state event must be ignored")
	}
}

func TestArchiveRefreshRecognizesArchiveAndRegularLowCompletion(t *testing.T) {
	cases := []struct {
		name  string
		event any
		want  bool
	}{
		{name: "archive", event: &events.Archive{}, want: true},
		{name: "regular low completion", event: &events.AppStateSyncComplete{Name: appstate.WAPatchRegularLow}, want: true},
		{name: "regular completion", event: &events.AppStateSyncComplete{Name: appstate.WAPatchRegular}},
		{name: "nil archive", event: (*events.Archive)(nil)},
		{name: "nil completion", event: (*events.AppStateSyncComplete)(nil)},
		{name: "unrelated", event: &events.Connected{}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := archiveRefreshEvent(tc.event); got != tc.want {
				t.Fatalf("archiveRefreshEvent() = %v, want %v", got, tc.want)
			}
		})
	}
}

func TestChatSyncEventPreservesIdentityAndTimestamp(t *testing.T) {
	chat := types.NewJID("1234567890", types.DefaultUserServer)
	cases := []struct {
		name string
		id   string
		ts   uint64
		want int64
		ok   bool
	}{
		{name: "timestamp", id: chat.String(), ts: 42, want: 42, ok: true},
		{name: "empty timestamp", id: chat.String(), want: 0, ok: true},
		{name: "invalid chat", id: "1.2.3@server"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got, ok := chatSyncEventFromConversation(nil, &waHistorySync.Conversation{ID: &tc.id, LastMsgTimestamp: &tc.ts})
			if ok != tc.ok {
				t.Fatalf("ok = %v, want %v", ok, tc.ok)
			}
			if ok && (got.chat != chat || got.lastMessageTime != tc.want) {
				t.Fatalf("chat event = %#v, want %v at %d", got, chat, tc.want)
			}
		})
	}
}

func TestHistoryChatRegistrationMatchesNormalizedMessageIdentity(t *testing.T) {
	lid := types.NewJID("123", types.HiddenUserServer)
	pn := types.NewJID("15551234567", types.DefaultUserServer)
	unmapped := types.NewJID("456", types.HiddenUserServer)
	client := &whatsmeow.Client{Store: &store.Device{
		LIDs: participantIdentityLIDStore{pnByLID: map[types.JID]types.JID{lid: pn}},
	}}
	for _, tc := range []struct {
		name string
		chat types.JID
		want types.JID
	}{
		{name: "verified alias", chat: lid, want: pn},
		{name: "unverified alias", chat: unmapped, want: unmapped},
	} {
		t.Run(tc.name, func(t *testing.T) {
			id := tc.chat.String()
			conversation := &waHistorySync.Conversation{ID: &id, LastMsgTimestamp: proto.Uint64(42)}
			registration, ok := chatSyncEventFromConversation(client, conversation)
			if !ok || registration.chat != tc.want || registration.lastMessageTime != 42 {
				t.Fatalf("registration = %#v, ok = %v; want %v at 42", registration, ok, tc.want)
			}
			if registration.sourceChat != tc.chat {
				t.Fatalf("source chat = %v, want original %v", registration.sourceChat, tc.chat)
			}
			parsed, err := client.ParseWebMessage(registration.sourceChat, &waWeb.WebMessageInfo{
				Key:     &waCommon.MessageKey{RemoteJID: &id},
				Message: &waE2E.Message{Conversation: proto.String("history text")},
			})
			if err != nil {
				t.Fatal(err)
			}
			messageInfo := normalizeMessageInfoWithClient(client, parsed.Info)
			if messageInfo.Chat != registration.chat || parsed.Message.GetConversation() != "history text" {
				t.Fatalf("message chat = %v, text = %q; want %v and original text", messageInfo.Chat, parsed.Message.GetConversation(), registration.chat)
			}
		})
	}
}

func TestCountSyncMessagesIncludesEmptyAndNilConversations(t *testing.T) {
	if got := countSyncMessages([]*waHistorySync.Conversation{
		{Messages: []*waHistorySync.HistorySyncMsg{{}, {}}},
		{},
		nil,
	}); got != 2 {
		t.Fatalf("countSyncMessages() = %d, want 2", got)
	}
}

func TestHistorySyncDispatchKeepsProgressChatAndMessageOrdering(t *testing.T) {
	source, err := os.ReadFile("sync_events.go")
	if err != nil {
		t.Fatal(err)
	}
	body, ok := extractFunctionBody(string(source), "func dispatchHistorySync(")
	if !ok {
		t.Fatal("dispatchHistorySync function body not found")
	}
	for _, fragment := range []string{
		"C.malloc(C.size_t(unsafe.Sizeof(uint8(0)))",
		"EventTypeSyncProgress",
		"C.free(unsafe.Pointer(cpercent))",
		"EventTypeChat",
		"C.free(unsafe.Pointer(payload.chat))",
		"C.free(unsafe.Pointer(payload))",
		"conversation.GetMessages()",
		"dispatchMessage(parsed)",
	} {
		if !strings.Contains(body, fragment) {
			t.Fatalf("history sync dispatch must contain %q", fragment)
		}
	}
	if strings.Index(body, "EventTypeSyncProgress") > strings.Index(body, "EventTypeChat") {
		t.Fatal("sync progress must be emitted before chat lifecycle events")
	}
	chatCallbackIndex := strings.Index(body, "C.callSyncEventCallback(eventHandler, &C.Event{\n\t\t\tkind: C.uint8_t(EventTypeChat)")
	chatCleanupIndex := strings.Index(body, "C.free(unsafe.Pointer(payload.chat))")
	payloadCleanupIndex := strings.Index(body, "C.free(unsafe.Pointer(payload))")
	if chatCallbackIndex < 0 || chatCleanupIndex < 0 || payloadCleanupIndex < 0 || chatCallbackIndex > chatCleanupIndex || chatCleanupIndex > payloadCleanupIndex {
		t.Fatal("history chat callback payload allocations must be freed after the callback")
	}
}
