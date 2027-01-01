#!/bin/sh
set -eu

# This fixture records wire bytes only when the test explicitly passes --trace PATH.
trace=
delay_initialize=0
while [ "$#" -gt 0 ]; do
    case "$1" in
      --trace) [ "$#" -ge 2 ] || exit 64; trace=$2; shift 2 ;;
      --delay-initialize) delay_initialize=1; shift ;;
      *) exit 64 ;;
    esac
done
log_wire() {
    [ -z "$trace" ] || printf '%s %s\n' "$1" "$2" >> "$trace"
}

fail_close=0
emit() { log_wire agent "$1"; printf '%s\n' "$1"; }
reply() { emit "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":$1}"; }
update() { emit "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"test-session\",\"update\":$1}}"; }
while IFS= read -r line; do
    log_wire client "$line"
    id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        echo initialize >> requests
        if [ "$delay_initialize" = 1 ]; then : > initialize-received; sleep 60; fi
        case "$line" in *'"clientCapabilities":{}'*) : ;; *) exit 8 ;; esac
        reply '{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{},"close":{}}}}' ;;
      *'"method":"session/new"'*) echo new >> requests; reply '{"sessionId":"test-session"}' ;;
      *'"method":"session/resume"'*) echo resume >> requests; reply '{}' ;;
      *'"method":"session/close"'*) echo close >> requests; if [ "$fail_close" = 1 ]; then exit 13; fi; reply '{}' ;;
      *'"method":"session/cancel"'*) continue ;;
      *'"method":"session/prompt"'*)
        echo prompt >> requests
        case "$line" in
          *provider-error-fixture*)
            emit '{"jsonrpc":"2.0","id":3,"error":{"code":-32603,"message":"provider diagnostic secret"}}'
            continue ;;
          *provider-wrong-error-id*)
            emit '{"jsonrpc":"2.0","id":44,"error":{"code":-32603,"message":"private diagnostic"}}'
            continue ;;
          *provider-malformed-error*)
            emit '{"jsonrpc":"2.0","id":3,"error":{"code":"-32603","message":"private diagnostic"}}'
            continue ;;
          *cancel-write-failure*)
            echo 'api_key: diagnostic-secret' >&2
            exec 0<&-; echo cancel-write-closed >> requests; sleep 1; exit 0 ;;
          *close-failure*) fail_close=1 ;;
          *edit-evidence-fixture*)
            update '{"sessionUpdate":"tool_call","toolCallId":"edit-one","title":"private input sentinel","status":"in_progress","locations":[{"path":"hand.txt"}],"rawInput":{"text":"private input sentinel"}}'
            printf 'fixture edit\n' > written.txt
            update '{"sessionUpdate":"tool_call_update","toolCallId":"edit-one","kind":"edit","status":"completed","locations":[{"path":"hand.txt"}],"content":[{"type":"diff","path":"written.txt","newText":"private input sentinel"},{"type":"content","path":"hand.txt","content":{"type":"text","text":"private input sentinel"}}]}'
            update '{"sessionUpdate":"tool_call","toolCallId":"future-kind","kind":"read","status":"in_progress"}'
            update '{"sessionUpdate":"tool_call_update","toolCallId":"future-kind","kind":"future_kind","status":"completed","rawOutput":{"text":"private input sentinel"}}'
            update '{"sessionUpdate":"tool_call","toolCallId":"location-only","kind":"edit","status":"completed","locations":[{"path":"hand.txt"}]}'
            update '{"sessionUpdate":"tool_call","toolCallId":"failed-edit","title":"Failed edit","kind":"edit","status":"failed","locations":[{"path":"hand.txt"}]}'
            update '{"sessionUpdate":"tool_call","toolCallId":"retyped","title":"Corrected","kind":"edit","status":"in_progress","locations":[{"path":"hand.txt"}]}'
            update '{"sessionUpdate":"tool_call_update","toolCallId":"retyped","status":"completed","kind":"read"}'
            reply '{"stopReason":"end_turn"}'
            continue ;;
          *permission-fixture*)
            emit '{"jsonrpc":"2.0","id":"tool-a","method":"session/request_permission","params":{"sessionId":"test-session","toolCall":{"toolCallId":"fixture-operation","title":"Inspect synthetic file","kind":"read"},"options":[{"optionId":"yes","name":"Allow once","kind":"allow_once"},{"optionId":"no","name":"Reject","kind":"reject_once"}]}}'
            IFS= read -r answer; log_wire client "$answer"
            case "$answer" in
                *'"method":"session/cancel"'*) IFS= read -r decision; log_wire client "$decision"; echo cancelled >> requests; reply '{"stopReason":"cancelled"}'; continue ;;
                *'"optionId":"no"'*) echo rejected >> requests ;;
                *) exit 9 ;;
            esac ;;
          *slow-fixture*)
            IFS= read -r cancel; log_wire client "$cancel"
            case "$cancel" in *'"method":"session/cancel"'*) reply '{"stopReason":"cancelled"}'; continue ;; *) exit 10 ;; esac ;;
          *foreign-fixture*)
            emit '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"different-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"wrong reply"}}}}'
            continue ;;
        esac
        update '{"sessionUpdate":"plan","entries":[{"content":"inspect","priority":"medium","status":"completed"}]}'
        update '{"sessionUpdate":"tool_call","toolCallId":"fixture-operation","title":"Inspect","kind":"read","status":"completed","locations":[{"path":"/synthetic/fixture"}]}'
        update '{"sessionUpdate":"usage_update","used":12,"size":6400}'
        update '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"verified "}}'
        update '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"fixture"}}'
        reply '{"stopReason":"end_turn"}' ;;
      *) exit 11 ;;
    esac
done
