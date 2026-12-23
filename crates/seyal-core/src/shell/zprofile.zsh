# Same as zshenv.zsh: the user's login file runs at top level. zshenv.zsh set the state
# (_seyal_priv, _seyal_uzd), including a ZDOTDIR the user's .zshenv may have moved.
if [[ -n $_seyal_uzd ]]; then ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
[[ -r ${ZDOTDIR:-$HOME}/.zprofile ]] && builtin source -- "${ZDOTDIR:-$HOME}/.zprofile"
_seyal_uzd=${ZDOTDIR-}
ZDOTDIR=$_seyal_priv
