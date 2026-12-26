# The user's .zshrc runs at top level (see zshenv.zsh), then Seyal's hooks load.
if [[ -n $_seyal_uzd ]]; then ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
# A global /etc/zshrc runs before this file, while ZDOTDIR still pointed at Seyal's private
# directory, so a stock line like `HISTFILE=${ZDOTDIR:-$HOME}/.zsh_history` (Apple ships one)
# aimed shell history at a hidden Seyal file. If HISTFILE ended up inside the private directory,
# point it back at the user's default before the user's .zshrc runs (so a HISTFILE the user sets
# there still wins), and move any history already written so nothing is lost.
if [[ ${HISTFILE-} == "$_seyal_priv/"* ]]; then
  _seyal_hist=${ZDOTDIR:-$HOME}/.zsh_history
  if [[ $HISTFILE != "$_seyal_hist" && -f $HISTFILE && ! -e $_seyal_hist ]]; then
    command mv -- "$HISTFILE" "$_seyal_hist" 2>/dev/null
  fi
  HISTFILE=$_seyal_hist
  unset _seyal_hist
fi
[[ -r ${ZDOTDIR:-$HOME}/.zshrc ]] && builtin source -- "${ZDOTDIR:-$HOME}/.zshrc"
# Startup is over: give the user their ZDOTDIR back (.zlogin is read from it).
_seyal_uzd=${ZDOTDIR-}
if [[ -n $_seyal_uzd ]]; then export ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
unset SEYAL_USER_ZDOTDIR
if [[ -o interactive && -t 1 && -z ${_SEYAL_INTEG-} ]]; then
  builtin source -- "$_seyal_priv/seyal-integration.zsh"
fi
unset _seyal_priv _seyal_uzd
