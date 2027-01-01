# Seyal shell integration for zsh: prompt marks (OSC 133) and the directory (OSC 7).
# Only marks are printed; the prompt text is never changed (a zero-width mark where it ends is added).
typeset -g _SEYAL_INTEG=1
typeset -gi _seyal_ran=0

_seyal_encode() {
  emulate -L zsh
  unsetopt multibyte xtrace
  local _seyal_text=$1 _seyal_byte _seyal_index
  _seyal_encoded=
  for (( _seyal_index = 1; _seyal_index <= ${#_seyal_text}; ++_seyal_index )); do
    _seyal_byte=${_seyal_text[_seyal_index]}
    case $_seyal_byte in
      [a-zA-Z0-9/_.~-]) _seyal_encoded+=$_seyal_byte ;;
      *) builtin printf -v _seyal_byte '%%%02X' "'$_seyal_byte"; _seyal_encoded+=$_seyal_byte ;;
    esac
  done
}

_seyal_cwd() {
  emulate -L zsh
  local _seyal_encoded
  _seyal_encode "$PWD"
  printf '\e]7;file://%s%s\a' "${HOST-}" "$_seyal_encoded"
}

# First in precmd_functions: $? is still the command's status here.
_seyal_precmd() {
  local _seyal_precmd_status=$?
  if [[ ! -o xtrace && -n ${_seyal_command_key-} && ${precmd_functions[1]-} == _seyal_precmd ]]; then
    _seyal_early_end
  fi
  emulate -L zsh
  unsetopt xtrace
  if (( _seyal_ran )); then
    printf '\e]133;D;%d\a' $_seyal_precmd_status
    _seyal_command_report "D;$_seyal_precmd_status;E"
    _seyal_ran=0
  fi
  _seyal_cwd
  # Keep the prompt mark last, after the prompt's own hooks have run.
  if [[ ${(t)precmd_functions-} != *readonly* ]]; then
    precmd_functions=(${${precmd_functions[@]-}:#_seyal_mark} _seyal_mark)
  fi
}

# The mark where the prompt ends (OSC 133;B) rides in the prompt itself, as zero-width text.
typeset -g _seyal_pe=$'%{\e]133;B\a%}'
_seyal_command_report() {
  emulate -L zsh
  unsetopt xtrace
  [[ -n ${_seyal_command_key-} ]] &&
    builtin printf '\e]7503;%s;%s\a' "$_seyal_command_key" "$1"
  return 0
}

_seyal_mark() {
  printf '\e]133;A\a'
  _seyal_command_report A
  if [[ -o promptpercent && ${(t)PS1-} != *readonly* && ${(t)PROMPT-} != *readonly* &&
        ${(t)prompt-} != *readonly* && ${PS1-} != *"$_seyal_pe" ]]; then
    PS1+=$_seyal_pe
  fi
  # A Kubernetes pane: say whether KUBECONFIG still starts with the pane's own file. Here,
  # after the user's hooks, so that a change they made at this prompt is seen.
  if [[ -n ${SEYAL_KUBE_FRONT-} ]]; then
    # No pattern groups: a startup file may have set sh_glob, under which they do not parse.
    if [[ ${KUBECONFIG-} == "$SEYAL_KUBE_FRONT" || ${KUBECONFIG-} == "$SEYAL_KUBE_FRONT":* ]]; then
      printf '\e]7502;kube;1\a'
    else
      printf '\e]7502;kube;0\a'
    fi
  fi
}

_seyal_command_start() {
  [[ -o xtrace ]] && return 0
  local _seyal_prompt_percent=$options[promptpercent]
  local _seyal_marker=${PROMPT_EOL_MARK-'%B%S%#%s%b'}
  local _seyal_named=0
  if (( $+functions[precmd] )); then
    if [[ $functions[precmd] == "${_seyal_startup_precmd-}" && -o promptsp && -o promptcr ]]; then
      _seyal_named=1
    else
      _seyal_named=2
    fi
  fi
  emulate -L zsh
  unsetopt xtrace multibyte
  [[ -n ${_seyal_command_key-} ]] || return 0
  local _seyal_text=$1 _seyal_encoded= _seyal_width
  if [[ -z $_seyal_text ]]; then
    _seyal_encoded='!history'
  elif (( ${#_seyal_text} > 16384 )); then
    _seyal_encoded='!too_long'
  else
    _seyal_encode "$_seyal_text"
  fi
  _seyal_command_report "C;$_seyal_encoded"
  # Describe the native partial-line marker so Core can recognize it without
  # assigning PROMPT_EOL_MARK or expanding arbitrary user prompt expressions.
  (( _seyal_named != 2 )) || return 0
  typeset -gH +x _seyal_eol_input=$_seyal_marker
  if [[ $_seyal_marker == '%B%S%#%s%b' && $_seyal_prompt_percent == on ]]; then
    _seyal_marker=${(%)_seyal_marker}
    _seyal_width=1
  elif [[ $_seyal_marker == [^[:space:]]* && $_seyal_marker != *[^[:print:]]* &&
          $_seyal_marker != *['%$`\']* && ${#_seyal_marker} -le 64 ]]; then
    _seyal_width=${#_seyal_marker}
  else
    return 0
  fi
  _seyal_encode "$_seyal_marker"
  _seyal_command_report "P;$_seyal_width;${COLUMNS-};$_seyal_named;$_seyal_encoded"
}

_seyal_early_end() {
  (( _seyal_ran )) || return 0
  # A hook can remove itself before our array callback, so silence from the
  # current hook list is insufficient when there is no native boundary.
  [[ -o promptsp && -o promptcr ]] || return 0
  # A named hook installed later can print before we know where output ended.
  if (( $+functions[precmd] )); then
    [[ $functions[precmd] == "${_seyal_startup_precmd-}" ]] || return 0
  fi
  if [[ ${_seyal_eol_input-} == "${PROMPT_EOL_MARK-%B%S%#%s%b}" ]]; then
    _seyal_command_report "Z;${COLUMNS-}"
  fi
}

_seyal_preexec() {
  _seyal_ran=1
  printf '\e]133;C\a'
  _seyal_command_start "$1"
}

# Leave the named hook intact. Core can seal before a startup hook only
# when the shell itself drew one recognizable partial-line marker.
if (( ${+_seyal_command_key} && $+functions[precmd] )); then
  typeset -gH +x _seyal_startup_precmd=$functions[precmd]
fi
if [[ ${(t)precmd_functions-} != *readonly* ]]; then
  precmd_functions=(_seyal_precmd ${${precmd_functions[@]-}:#(_seyal_precmd|_seyal_mark)} _seyal_mark)
fi
if [[ ${(t)preexec_functions-} != *readonly* ]]; then preexec_functions+=(_seyal_preexec); fi
if [[ ${(t)chpwd_functions-} != *readonly* ]]; then chpwd_functions+=(_seyal_cwd); fi

# Some prompt builders run after precmd_functions or replace PROMPT from ZLE.
# At line-init the initial prompt is already drawn and the cursor is at input.
_seyal_zle_prompt_end() {
  if [[ ${CONTEXT-} == start && ${CURSOR-} == 0 && ${PS1-} != *"$_seyal_pe" ]]; then
    builtin printf '\e]133;B\a'
  fi
}
if [[ -o zle ]]; then
  () {
    autoload -Uz add-zle-hook-widget
    add-zle-hook-widget line-init _seyal_zle_prompt_end 2>/dev/null || :
  }
fi
