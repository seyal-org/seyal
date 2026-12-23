# The user's .zshrc runs at top level (see zshenv.zsh), then Seyal's hooks load.
if [[ -n $_seyal_uzd ]]; then ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
[[ -r ${ZDOTDIR:-$HOME}/.zshrc ]] && builtin source -- "${ZDOTDIR:-$HOME}/.zshrc"
# Startup is over: give the user their ZDOTDIR back (.zlogin is read from it).
_seyal_uzd=${ZDOTDIR-}
if [[ -n $_seyal_uzd ]]; then export ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
unset SEYAL_USER_ZDOTDIR
if [[ -o interactive && -t 1 && -z ${_SEYAL_INTEG-} ]]; then
  builtin source -- "$_seyal_priv/seyal-integration.zsh"
fi
unset _seyal_priv _seyal_uzd
