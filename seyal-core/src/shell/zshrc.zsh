_seyal_user .zshrc
# Startup is over: give the user their ZDOTDIR back (.zlogin is read from it).
if [[ -n $_seyal_uzd ]]; then export ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
unset SEYAL_USER_ZDOTDIR
if [[ -o interactive && -t 1 && -z ${_SEYAL_INTEG-} ]]; then
  builtin source -- "$_seyal_priv/seyal-integration.zsh"
fi
unfunction _seyal_user
unset _seyal_priv _seyal_uzd
