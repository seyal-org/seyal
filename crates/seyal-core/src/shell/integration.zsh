# Seyal shell integration for zsh: prompt marks (OSC 133) and the directory (OSC 7).
# Only marks are printed; the prompt text is never changed (a zero-width mark where it ends is added).
typeset -g _SEYAL_INTEG=1
typeset -gi _seyal_ran=0

_seyal_uri() {
  emulate -L zsh
  local LC_ALL=C str=$PWD c out= i
  for (( i = 1; i <= ${#str}; ++i )); do
    c=${str[i]}
    case $c in
      [a-zA-Z0-9/_.~-]) out+=$c ;;
      *) out+=$(printf '%%%02X' "'$c") ;;
    esac
  done
  REPLY=$out
}

_seyal_cwd() {
  emulate -L zsh
  _seyal_uri
  printf '\e]7;file://%s%s\a' "${HOST}" "$REPLY"
}

# First in precmd_functions: $? is still the command's status here.
_seyal_precmd() {
  local ret=$?
  if (( _seyal_ran )); then
    printf '\e]133;D;%d\a' $ret
    _seyal_command_report "D;$ret"
    _seyal_ran=0
  fi
  _seyal_cwd
  # Keep the prompt mark last, after the prompt's own hooks have run.
  precmd_functions=(${precmd_functions:#_seyal_mark} _seyal_mark)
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
  [[ $PS1 == *"$_seyal_pe" ]] || PS1+=$_seyal_pe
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
  emulate -L zsh
  unsetopt xtrace
  [[ -n ${_seyal_command_key-} ]] || return 0
  local LC_ALL=C line=$1 encoded= c i
  if (( ${#line} <= 16384 )); then
    for (( i = 1; i <= ${#line}; ++i )); do
      c=${line[i]}
      case $c in
        [a-zA-Z0-9/_.~-]) encoded+=$c ;;
        *) builtin printf -v c '%%%02X' "'$c"; encoded+=$c ;;
      esac
    done
  fi
  _seyal_command_report "C;$encoded"
}

_seyal_preexec() {
  _seyal_ran=1
  printf '\e]133;C\a'
  _seyal_command_start "$1"
}

precmd_functions=(_seyal_precmd ${precmd_functions:#(_seyal_precmd|_seyal_mark)} _seyal_mark)
preexec_functions+=(_seyal_preexec)
chpwd_functions+=(_seyal_cwd)
