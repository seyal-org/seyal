# Seyal shell integration for bash. bash is started with --rcfile pointing here, so this file
# first does what a login shell would (/etc/profile, then the first user profile), then adds
# prompt marks (OSC 133) and the directory (OSC 7). The prompt text is never changed (a zero-width mark where it ends is added).
# The runtime removes the key file on the first private report or when the shell ends.
if [[ -n ${SEYAL_COMMAND_KEY_FILE-} ]]; then
  if [[ -f $SEYAL_COMMAND_KEY_FILE ]] &&
    IFS= builtin read -r __seyal_command_key 2>/dev/null <"$SEYAL_COMMAND_KEY_FILE"; then
    export -n __seyal_command_key
    __seyal_reporting=1
  fi
  unset SEYAL_COMMAND_KEY_FILE
fi
if [ -r /etc/profile ]; then . /etc/profile; fi
for __seyal_f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
  if [ -r "$__seyal_f" ]; then . "$__seyal_f"; break; fi
done
unset __seyal_f

if [[ $- == *i* && -t 1 && -z ${_SEYAL_INTEG-} ]]; then
  _SEYAL_INTEG=1
  __seyal_ran=0
  __seyal_hist=
  __seyal_ready=0

  __seyal_encode() {
    local LC_ALL=C s=$1 i c out=
    for ((i = 0; i < ${#s}; i++)); do
      c=${s:i:1}
      case $c in
        [a-zA-Z0-9/_.~-]) out+=$c ;;
        *) builtin printf -v c '%%%02X' "'$c"; out+=$c ;;
      esac
    done
    __seyal_encoded=$out
  }

  __seyal_report() {
    [[ ${__seyal_reporting-} == 1 ]] || return 0
    local traced=
    if [[ $- == *x* ]]; then traced=1; set +x; fi
    builtin printf '\e]7503;%s;%s\a' "$__seyal_command_key" "$1"
    if [[ -n $traced ]]; then set -x; fi
  }

  __seyal_read_history() {
    # The sentinel keeps trailing newlines during command substitution. The
    # number is separated from the complete entry by Bash's two-space field.
    h=$(HISTTIMEFORMAT= builtin history 1; builtin printf .)
    h=${h%$'\n.'}
    h=${h#"${h%%[![:blank:]]*}"}
    n=${h%%[!0-9]*}
  }

  __seyal_whole_history() {
    [[ -z ${__seyal_ps0-} ]] && return 0
    # A multiline bracketed paste can reach the parser without a PS2 prompt.
    # Require a known readline configuration before offering exact text.
    local settings
    settings=$(builtin bind -v 2>/dev/null) || return 1
    [[ $settings == *'set enable-bracketed-paste off'* ]]
  }

  __seyal_command_start() {
    [[ ${__seyal_reporting-} == 1 ]] || return 0
    local LC_ALL=C h n line __seyal_encoded='!history'
    __seyal_read_history
    # PS2 detects continued input even where Bash does not advance LINENO.
    # With history expansion enabled, the entry can differ from the typed line.
    if [[ $__seyal_more == 0 && ${PS2-} == "$__seyal_ps2"* && $- != *H* && -n $n && $h == "$n  "* ]] &&
       shopt -q promptvars && __seyal_whole_history &&
       (( $1 == __seyal_last_line + 1 && n == ${__seyal_hist:-0} + 1 )); then
      line=${h#"$n  "}
      if (( ${#line} > 16384 )); then
        __seyal_encoded='!too_long'
      else
        __seyal_encode "$line"
      fi
    fi
    __seyal_report "C;${__seyal_encoded:-!history}"
  }

  # First in PROMPT_COMMAND: $? is still the command's status here.
  __seyal_pc() {
    local ret=$? h n __seyal_encoded
    __seyal_last_line=$1
    if [[ $__seyal_ran == 1 ]]; then
      __seyal_report "D;$ret"
      printf '\e]133;D;%d\a' "$ret"
      __seyal_ran=0
    elif [[ -z ${__seyal_ps0-} ]]; then
      # The legacy status mark works even when a user's DEBUG trap owns the hook.
      __seyal_read_history
      if [[ -n $n && $n != "$__seyal_hist" ]]; then printf '\e]133;D;%d\a' "$ret"; fi
    fi
    __seyal_encode "$PWD"
    printf '\e]7;file://%s%s\a' "${HOSTNAME-}" "$__seyal_encoded"
    printf '\e]133;A\a'
    return "$ret"
  }

  # Last in PROMPT_COMMAND, after the user's hooks have set PS1: the mark where the prompt ends
  # (OSC 133;B) rides in the prompt itself, as zero-width text.
  # Evaluate the assignment during secondary-prompt expansion, printing zero bytes.
  __seyal_empty=
  __seyal_ps2='${__seyal_empty:$((__seyal_more=1)):0}'
  __seyal_pe=$'\\[\e]133;B\a\\]'
  __seyal_pb() {
    local ret=$? h n
    [[ $PS1 == *"$__seyal_pe" ]] || PS1+=$__seyal_pe
    # A Kubernetes pane: say whether KUBECONFIG still starts with the pane's own file. Here,
    # after the user's hooks, so that a change they made at this prompt is seen.
    if [[ -n ${SEYAL_KUBE_FRONT-} ]]; then
      if [[ ${KUBECONFIG-}: == "$SEYAL_KUBE_FRONT":* ]]; then
        printf '\e]7502;kube;1\a'
      else
        printf '\e]7502;kube;0\a'
      fi
    fi
    if [[ ${__seyal_ps0-} == 1 && ${__seyal_reporting-} == 1 ]]; then
      # The user's PS0 prints before the range. When promptvars is off, avoid
      # showing a literal command substitution in the prompt.
      PS0=${PS0-}
      PS0=${PS0%"$__seyal_private_ps0"}
      if shopt -q promptvars; then PS0+=$__seyal_private_ps0; fi
    fi
    __seyal_report A
    if [[ ${__seyal_reporting-} == 1 || -z ${__seyal_ps0-} ]]; then
      __seyal_read_history
      __seyal_hist=$n
    fi
    if [[ ${__seyal_reporting-} == 1 ]]; then
      PS2=${PS2-}
      PS2=${PS2#"$__seyal_ps2"}
      __seyal_more=1
      if shopt -q promptvars; then
        __seyal_more=0
        PS2=$__seyal_ps2$PS2
      fi
    fi
    __seyal_ready=1
    return "$ret"
  }

  if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a"* ]]; then
    PROMPT_COMMAND=('__seyal_pc "$LINENO"' "${PROMPT_COMMAND[@]}" __seyal_pb)
  else
    PROMPT_COMMAND='__seyal_pc "$LINENO"'${PROMPT_COMMAND:+;$PROMPT_COMMAND}$'\n'__seyal_pb
  fi

  if ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))); then
    __seyal_ps0=1
    # PS0 is shown after Enter, before the command runs; the arithmetic records that it did.
    __seyal_private_ps0='$(__seyal_command_start "$LINENO")'
    PS0=$'\e]133;C;$((__seyal_ran=1))\a'"${PS0-}"
  elif [[ ${__seyal_reporting-} == 1 && -z $(trap -p DEBUG) ]]; then
    # The first top-level execution after each prompt starts the range once.
    __seyal_debug() {
      __seyal_ready=0
      if [[ $1 != "__seyal_pc "* ]]; then
        __seyal_ran=1
        builtin printf '\e]133;C\a'
        __seyal_command_start "$2"
      fi
    }
    # Keep the trap on one line so LINENO is the top-level parser's line.
    trap 'if [[ $__seyal_ready == 1 && $BASH_SUBSHELL == 0 && -z ${FUNCNAME[0]-} ]]; then __seyal_debug "$BASH_COMMAND" "$LINENO"; fi' DEBUG
  fi
fi
