# Seyal shell integration: startup files that run the user's own files first.
# Seyal points ZDOTDIR at this directory only while zsh starts up; the user's
# ZDOTDIR (SEYAL_USER_ZDOTDIR, empty when they have none) is restored at the end of .zshrc.
# The user's file is sourced at top level, not inside a function: a `typeset` or a change to
# fpath/path made in a function is local to it and would be lost when it returns.
_seyal_read_command_key() {
  emulate -L zsh
  local REPLY fd
  [[ -n ${SEYAL_COMMAND_REPORT_SOCKET-} ]] || return 0
  zmodload zsh/net/socket 2>/dev/null || return 0
  zsocket "$SEYAL_COMMAND_REPORT_SOCKET" 2>/dev/null || return 0
  typeset -gH +x _seyal_command_key
  fd=$REPLY
  IFS= builtin read -r -t 0.5 -u "$fd" _seyal_command_key
  exec {fd}<&-
}
_seyal_read_command_key
unfunction _seyal_read_command_key
unset SEYAL_COMMAND_REPORT_SOCKET
_seyal_priv=$ZDOTDIR
_seyal_uzd=${SEYAL_USER_ZDOTDIR-}
if [[ -n $_seyal_uzd ]]; then ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && builtin source -- "${ZDOTDIR:-$HOME}/.zshenv"
# The user's file may have moved ZDOTDIR; later files come from there.
_seyal_uzd=${ZDOTDIR-}
ZDOTDIR=$_seyal_priv
