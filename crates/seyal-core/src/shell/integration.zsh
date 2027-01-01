# Seyal shell integration for zsh: prompt marks (OSC 133) and the directory (OSC 7).
# Only marks are printed; the prompt text is never changed (a zero-width mark where it ends is added).
_seyal_encode() {
  builtin emulate -L zsh
  builtin unsetopt multibyte
  builtin local LC_ALL=C _seyal_text="$1" _seyal_byte _seyal_index
  _seyal_encoded=
  for (( _seyal_index = 1; _seyal_index <= ${#_seyal_text}; ++_seyal_index )); do
    _seyal_byte=${_seyal_text[_seyal_index]}
    case $_seyal_byte in
      [a-zA-Z0-9/_.~-]) _seyal_encoded+=$_seyal_byte ;;
      *) builtin printf -v _seyal_byte '%%%02X' "'$_seyal_byte"; _seyal_encoded+=$_seyal_byte ;;
    esac
  done
}

# First in precmd_functions: $? is still the command's status here.
_seyal_precmd() {
  {
    builtin local _seyal_precmd_status=$? _seyal_first=1
    if [[ -o ksharrays ]]; then _seyal_first=0; fi
    if [[ ! -o xtrace && -n ${_seyal_command_key-} &&
          ${precmd_functions[_seyal_first]-} == _seyal_precmd ]]; then
      _seyal_early_end
    fi
    builtin emulate -L zsh
    builtin unsetopt xtrace
  } 2>/dev/null
  if (( _seyal_ran )); then
    builtin printf '\e]133;D;%d\a' "$_seyal_precmd_status"
    _seyal_command_report "D;$_seyal_precmd_status;E"
    _seyal_ran=0
  fi
  _seyal_cwd
  # Keep the prompt mark last, after the prompt's own hooks have run.
  if [[ ${(t)precmd_functions-} != *readonly* ]]; then
    precmd_functions=("${(@)${(@)precmd_functions-}:#_seyal_mark}" _seyal_mark)
  fi
}

# The mark where the prompt ends (OSC 133;B) rides in the prompt itself, as zero-width text.
_seyal_command_report() {
  [[ -n ${_seyal_command_key-} ]] &&
    builtin printf '\e]7503;%s;%s\a' "$_seyal_command_key" "$1"
  builtin return 0
}

_seyal_mark() {
  {
    builtin local _seyal_tracing=${options[xtrace]}
    builtin setopt localoptions noxtrace
  } 2>/dev/null
  builtin printf '\e]133;A\a'
  if [[ $_seyal_tracing == off ]]; then _seyal_command_report A; fi
  if [[ -o promptpercent && ${(t)PS1-} != *readonly* && ${(t)PROMPT-} != *readonly* &&
        ${(t)prompt-} != *readonly* && ${PS1-} != *"$_seyal_pe" ]]; then
    PS1+=$_seyal_pe
  fi
  # A Kubernetes pane: say whether KUBECONFIG still starts with the pane's own file. Here,
  # after the user's hooks, so that a change they made at this prompt is seen.
  if [[ -n ${SEYAL_KUBE_FRONT-} ]]; then
    # No pattern groups: a startup file may have set sh_glob, under which they do not parse.
    if [[ ${KUBECONFIG-} == "$SEYAL_KUBE_FRONT" || ${KUBECONFIG-} == "$SEYAL_KUBE_FRONT":* ]]; then
      builtin printf '\e]7502;kube;1\a'
    else
      builtin printf '\e]7502;kube;0\a'
    fi
  fi
}

_seyal_command_start() {
  [[ -n ${_seyal_command_key-} ]] || builtin return 0
  builtin local _seyal_prompt_percent=${options[promptpercent]}
  builtin local _seyal_marker="${PROMPT_EOL_MARK-%B%S%#%s%b}"
  builtin emulate -L zsh
  builtin unsetopt multibyte
  builtin local _seyal_text="$1" _seyal_encoded= _seyal_width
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
  # The native marker alone cannot establish a boundary before a named precmd.
  (( ! ${+functions[precmd]} )) || builtin return 0
  builtin typeset -gH +x _seyal_eol_input=$_seyal_marker
  if [[ $_seyal_marker == '%B%S%#%s%b' && $_seyal_prompt_percent == on ]]; then
    _seyal_marker=${(%)_seyal_marker}
    _seyal_width=1
  elif [[ $_seyal_marker == [^[:space:]]* && $_seyal_marker != *[^[:print:]]* &&
          $_seyal_marker != *['%$`\']* && ${#_seyal_marker} -le 64 ]]; then
    _seyal_width=${#_seyal_marker}
  else
    builtin return 0
  fi
  _seyal_encode "$_seyal_marker"
  _seyal_command_report "P;$_seyal_width;${COLUMNS-};0;$_seyal_encoded"
}

_seyal_early_end() {
  (( _seyal_ran )) || builtin return 0
  # A hook can remove itself before our array callback, so silence from the
  # current hook list is insufficient when there is no native boundary.
  [[ -o promptsp && -o promptcr ]] || builtin return 0
  # A named hook installed later can print before we know where output ended.
  (( ! ${+functions[precmd]} )) || builtin return 0
  if [[ ${_seyal_eol_input-} == "${PROMPT_EOL_MARK-%B%S%#%s%b}" ]]; then
    _seyal_command_report "Z;${COLUMNS-}"
  fi
}

_seyal_preexec() {
  {
    builtin local _seyal_tracing=${options[xtrace]}
    builtin setopt localoptions noxtrace
  } 2>/dev/null
  _seyal_ran=1
  builtin printf '\e]133;C\a'
  if [[ $_seyal_tracing == off ]]; then _seyal_command_start "$1"; fi
}

() {
  # Keep setup and its trace local. The option-dependent checks in the hooks
  # run later with the user's active options.
  builtin local _seyal_zle=${options[zle]}
  builtin emulate -L zsh
  builtin unsetopt xtrace

  # A traced cd can send nested traces to its own stderr. Give the directory
  # hook and widget local emulation before zsh enters either function.
  builtin emulate zsh +x -c '
    _seyal_cwd() {
      builtin local _seyal_encoded
      _seyal_encode "$PWD"
      # The release directory hook leaves the encoded path in REPLY.
      REPLY=$_seyal_encoded
      builtin printf "\e]7;file://%s%s\a" "${HOST-}" "$REPLY"
    }

    # Some prompt builders replace PROMPT after precmd_functions.
    _seyal_zle_prompt_end() {
      if [[ ${CONTEXT-} == start && ${CURSOR-} == 0 && ${PS1-} != *"$_seyal_pe" ]]; then
        builtin printf "\e]133;B\a"
      fi
    }
  '
  builtin typeset -g _SEYAL_INTEG=1 _seyal_pe=$'%{\e]133;B\a%}'
  builtin typeset -gi _seyal_ran=0
  if [[ ${(t)precmd_functions-} != *readonly* ]]; then
    builtin typeset -ga precmd_functions
    precmd_functions=(_seyal_precmd "${(@)${(@)precmd_functions-}:#(_seyal_precmd|_seyal_mark)}" _seyal_mark)
  fi
  if [[ ${(t)preexec_functions-} != *readonly* ]]; then
    builtin typeset -ga preexec_functions
    preexec_functions+=(_seyal_preexec)
  fi
  if [[ ${(t)chpwd_functions-} != *readonly* ]]; then
    builtin typeset -ga chpwd_functions
    chpwd_functions+=(_seyal_cwd)
  fi
  if [[ $_seyal_zle == on ]] && ! builtin zle -la zle-line-init; then
    builtin zle -N zle-line-init _seyal_zle_prompt_end
  fi
}
