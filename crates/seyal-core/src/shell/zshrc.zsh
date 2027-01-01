# The user's .zshrc runs at top level (see zshenv.zsh), then Seyal's hooks load.
if [[ -n $_seyal_uzd ]]; then ZDOTDIR=$_seyal_uzd; else unset ZDOTDIR; fi
# A global /etc/zshrc runs before this file, while ZDOTDIR still pointed at Seyal's private
# directory, so a stock line like `HISTFILE=${ZDOTDIR:-$HOME}/.zsh_history` (Apple ships one)
# aimed shell history at a hidden Seyal file. If HISTFILE ended up inside the private directory,
# point it back at the user's default before the user's .zshrc runs (so a HISTFILE the user sets
# there still wins), and move any history already written so nothing is lost.
if [[ ${HISTFILE-} == "$_seyal_priv/"* ]]; then
  _seyal_hist=${ZDOTDIR:-$HOME}/.zsh_history
  if [[ $HISTFILE != "$_seyal_hist" && -f $HISTFILE && ! -e $_seyal_hist && ! -L $_seyal_hist ]]; then
    # Never replaces a file, even one created just now: `ln` and a no-clobber redirection both
    # refuse an existing destination. The old file only goes once the destination holds it.
    if [[ ! -L $HISTFILE ]] && command ln -- "$HISTFILE" "$_seyal_hist" 2>/dev/null; then
      [[ $HISTFILE -ef $_seyal_hist ]] && command rm -f -- "$HISTFILE"
    else
      # No hard link (another file system, or HISTFILE is a link): copy, keep the old one.
      # The copy is completed beside the destination first, so the destination is never partial,
      # and only a file this shell created is removed.
      ( emulate zsh; setopt no_clobber; umask 077
        tmp=$_seyal_hist.seyal-$$
        : >"$tmp" || exit
        command cat -- "$HISTFILE" >>"$tmp" && command ln -- "$tmp" "$_seyal_hist"
        command rm -f -- "$tmp" ) 2>/dev/null
    fi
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
  () {
    # Keep tracing the user profile and commands without tracing hook setup.
    { builtin setopt localoptions; builtin unsetopt xtrace; } 2>/dev/null
    builtin source -- "$_seyal_priv/seyal-integration.zsh"
  }
fi
unset _seyal_priv _seyal_uzd
