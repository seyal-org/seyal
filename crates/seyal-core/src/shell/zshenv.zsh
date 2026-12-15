# Seyal shell integration: startup files that run the user's own files first.
# Seyal points ZDOTDIR at this directory only while zsh starts up; the user's
# ZDOTDIR (SEYAL_USER_ZDOTDIR, empty when they have none) is restored at the end of .zshrc.
_seyal_priv=$ZDOTDIR
_seyal_uzd=${SEYAL_USER_ZDOTDIR-}
_seyal_user() {
  if [[ -n $_seyal_uzd ]]; then ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
  local f=${ZDOTDIR:-$HOME}/$1
  [[ -r $f ]] && builtin source -- "$f"
  # The user's file may have moved ZDOTDIR; later files come from there.
  _seyal_uzd=${ZDOTDIR-}
  ZDOTDIR=$_seyal_priv
}
_seyal_user .zshenv
