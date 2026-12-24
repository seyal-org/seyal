#!/bin/sh
# STAND-IN agent for the session recorder's end-to-end check. It is not a real agent and its
# output is never live evidence. It reads lines, emits hook calls shaped like a real agent's
# ("$SEYAL_CLI" agent hook <kind> <event>, JSON on stdin) and behaves by keywords in the line:
#   "approval" -> asks "Allow this action?" and waits for a line
#   "long"     -> works for about 20 seconds
trap 'echo interrupted' INT
# Shapes as the installed hooks run them: UserPromptSubmit is `agent report working`, the others
# `agent hook <kind> <event>`; the hook JSON arrives on stdin.
hook() { # event, prompt
  body=$(printf '{"hook_event_name":"%s","session_id":"standin-1","prompt":"%s"}' "$1" "$2")
  if [ "$1" = UserPromptSubmit ]; then
    printf '%s' "$body" | "$SEYAL_CLI" agent report working >/dev/null 2>&1 || true
  else
    printf '%s' "$body" | "$SEYAL_CLI" agent hook claude "$1" >/dev/null 2>&1 || true
  fi
}
printf 'standin-ready\n> '
while IFS= read -r line; do
  [ -n "$line" ] || { printf '> '; continue; }
  hook UserPromptSubmit "$line"
  echo "working: $line"
  case $line in
    *approval*) hook PermissionRequest ""; printf 'Allow this action? (y/n) '; IFS= read -r answer; echo "answer: $answer" ;;
    *long*) i=0; while [ "$i" -lt 20 ]; do sleep 1; i=$((i + 1)); done ;;
  esac
  echo done
  hook Stop ""
  printf '> '
done
