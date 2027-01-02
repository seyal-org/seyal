# Seyal shell integration for bash. bash is started with --rcfile pointing here, so this file
# first does what a login shell would (/etc/profile, then the first user profile), then adds
# prompt marks (OSC 133) and the directory (OSC 7). The prompt text is never changed (a zero-width mark where it ends is added).
# bash 4.4 and later also mark where a command's output starts; older bash (macOS /bin/bash 3.2)
# gets prompt, status and directory marks only.
if [[ -n ${SEYAL_COMMAND_KEY_FILE-} ]]; then
  if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )) &&
     [[ -f $SEYAL_COMMAND_KEY_FILE ]]; then
    IFS= builtin read -r __seyal_command_key 2>/dev/null <"$SEYAL_COMMAND_KEY_FILE" || unset __seyal_command_key
    export -n __seyal_command_key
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

  __seyal_encode() {
    local __seyal_s=$1 __seyal_i __seyal_c __seyal_out=
    if __seyal_writable LC_ALL; then local LC_ALL=C; fi
    for ((__seyal_i = 0; __seyal_i < ${#__seyal_s}; __seyal_i++)); do
      __seyal_c=${__seyal_s:__seyal_i:1}
      case $__seyal_c in
        [a-zA-Z0-9/_.~-]) __seyal_out+=$__seyal_c ;;
        *) builtin printf -v __seyal_c '%%%02X' "'$__seyal_c"; __seyal_out+=$__seyal_c ;;
      esac
    done
    __seyal_encoded=$__seyal_out
  }

  __seyal_writable() {
    local __seyal_attrs
    __seyal_attrs=$(builtin declare -p "$1" 2>/dev/null) || return 0
    __seyal_attrs=${__seyal_attrs#declare -}
    [[ ${__seyal_attrs%% *} != *[rinlu]* ]]
  }

  __seyal_report() {
    if [[ $- != *x* && -n ${__seyal_command_key-} ]]; then
      builtin printf '\e]7503;%s;%s\a' "$__seyal_command_key" "$1"
    fi
  }

  # The newest history entry, as bash 4.4 and later keep it: its number in __seyal_en and its text
  # in __seyal_et, both empty when there is none, when tracing or function tracing is on (the
  # person's own DEBUG or ERR trap would run inside the command substitution) or in a
  # restricted shell (it refuses the redirection and says so).
  __seyal_entry() {
    __seyal_en= __seyal_et=
    [[ $- != *[xTEr]* ]] || return 0
    local __seyal_e
    # A HISTTIMEFORMAT made read-only cannot be emptied: then nothing is read, and nothing is
    # printed (the group's redirect hides bash's own message).
    __seyal_e=$({ HISTTIMEFORMAT=; } 2>/dev/null && builtin history 1 2>/dev/null) || return 0
    # "history" prints the number right-aligned, an asterisk or a space, a space, the text.
    __seyal_e=${__seyal_e#"${__seyal_e%%[![:space:]]*}"}
    __seyal_en=${__seyal_e%%[!0-9]*}
    if [[ -z $__seyal_en ]]; then return 0; fi
    __seyal_et=${__seyal_e#"$__seyal_en"??}
  }

  # The text of a command for the report, URL-encoded into __seyal_encoded. The marks that
  # occur in most commands are replaced in one pass each over the whole text; what is left
  # (bytes above ASCII, control characters) is done one distinct byte at a time, each over the
  # whole text, so an ordinary command in any language is quick; a long text with many distinct
  # such bytes (about 200 KB of passes) gives no report rather than a slow prompt.
  __seyal_encode_text() {
    local __seyal_s=$1 __seyal_c __seyal_e __seyal_p __seyal_n=0
    __seyal_encoded=
    # Bytes, not characters: a read-only LC_ALL cannot be set, and then there is no report.
    { local LC_ALL=C; } 2>/dev/null || return 1
    __seyal_s=${__seyal_s//"%"/%25}
    for __seyal_c in ' ' $'\t' $'\n' '!' '"' '#' '$' '&' "'" '(' ')' '*' '+' ',' ':' ';' '<' '=' '>' '?' '@' '[' '\' ']' '^' '`' '{' '|' '}'; do
      [[ $__seyal_s == *"$__seyal_c"* ]] || continue
      builtin printf -v __seyal_e '%%%02X' "'$__seyal_c"
      __seyal_s=${__seyal_s//"$__seyal_c"/$__seyal_e}
    done
    local __seyal_len=${#__seyal_s}
    while [[ $__seyal_s == *[!a-zA-Z0-9/_.~%-]* ]]; do
      (( ++__seyal_n <= 160 && __seyal_n * __seyal_len <= 262144 )) || return 1
      __seyal_p=${__seyal_s%%[!a-zA-Z0-9/_.~%-]*}
      __seyal_c=${__seyal_s:${#__seyal_p}:1}
      builtin printf -v __seyal_e '%%%02X' "'$__seyal_c"
      __seyal_s=${__seyal_s//"$__seyal_c"/$__seyal_e}
    done
    __seyal_encoded=$__seyal_s
  }

  # The command just run, for the window's Copy Command. Text is reported only when nothing could
  # have touched the history before this hook read it, and when the entry is the line's own: our
  # hook is still the first in PROMPT_COMMAND (a hook before it may have read another shell's
  # entries or rewritten the history), bash added exactly one entry for this line, and it is
  # still the newest. A command that bash did not record (HISTCONTROL, HISTIGNORE, a leading
  # space, a repeat under ignoredups, history switched off) or that edited the history has no
  # text and no button. When in doubt, nothing.
  __seyal_command_text() {
    local __seyal_encoded
    case ${PROMPT_COMMAND-} in __seyal_pc*) ;; *) return 0 ;; esac
    __seyal_entry
    [[ -n ${__seyal_command_key-} && -n ${__seyal_en-} && -n ${__seyal_et-} &&
       ${__seyal_hn-} != *[!0-9]* ]] || return 0
    # Exactly the entry this line added: not one another shell wrote to a shared history file
    # (`history -n`) while it ran, and not an earlier one when the line was kept out.
    [[ ${__seyal_h0-} != *[!0-9]* && -n ${__seyal_h0-} ]] || return 0
    (( __seyal_h0 == __seyal_en + 1 && __seyal_en == ${__seyal_hn:-0} + 1 )) || return 0
    if (( ${#__seyal_et} > 16384 )); then
      __seyal_encoded='!too_long'
    else
      __seyal_encode_text "$__seyal_et" || return 0
    fi
    __seyal_report "T;$__seyal_encoded"
  }

  # First in PROMPT_COMMAND: $? is still the command's status here.
  __seyal_pc() {
    local __seyal_status=$? __seyal_encoded
    if [[ ${__seyal_armed-} == 1 ]]; then
      # Only PS0's existing arithmetic sets this flag. The reader checks for
      # exactly one corresponding C;1 frame before accepting this completion.
      if [[ $__seyal_ran == 1 ]]; then
        __seyal_command_text
        __seyal_h0=
        __seyal_report "B;$__seyal_status"
      fi
      __seyal_armed=0
    fi
    if [[ -z ${__seyal_ps0-} ]]; then
      # No marker from PS0 (bash before 4.4): a new history entry means a command ran.
      local __seyal_entry
      if __seyal_writable HISTTIMEFORMAT; then
        __seyal_entry=$(HISTTIMEFORMAT= builtin history 1)
      else
        __seyal_entry=$(builtin history 1)
      fi
      __seyal_entry=${__seyal_entry#"${__seyal_entry%%[![:space:]]*}"}
      __seyal_entry=${__seyal_entry%%[[:space:]]*}
      if [[ -n $__seyal_entry && $__seyal_entry != "$__seyal_hist" ]]; then __seyal_ran=1; fi
      __seyal_hist=$__seyal_entry
    fi
    if [[ $__seyal_ran == 1 ]]; then
      printf '\e]133;D;%d\a' "$__seyal_status"
      __seyal_ran=0
    fi
    __seyal_encode "$PWD"
    printf '\e]7;file://%s%s\a' "${HOSTNAME-}" "$__seyal_encoded"
    printf '\e]133;A\a'
    return "$__seyal_status"
  }

  # Last in PROMPT_COMMAND, after the user's hooks have set PS1: the mark where the prompt ends
  # (OSC 133;B) rides in the prompt itself, as zero-width text.
  __seyal_pe=$'\\[\e]133;B\a\\]'
  __seyal_pb() {
    local __seyal_status=$?
    if [[ ${__seyal_ps0-} == 1 ]]; then
      # The history as it stands when the person starts typing (empty history: number 0).
      __seyal_entry
      __seyal_hn=${__seyal_en:-0}
      [[ $- != *[xTE]* ]] || __seyal_hn=x
    fi
    if [[ ${PS1-} != *"$__seyal_pe" ]] && __seyal_writable PS1; then PS1+=$__seyal_pe; fi
    # A Kubernetes pane: say whether KUBECONFIG still starts with the pane's own file. Here,
    # after the user's hooks, so that a change they made at this prompt is seen.
    if [[ -n ${SEYAL_KUBE_FRONT-} ]]; then
      if [[ ${KUBECONFIG-}: == "$SEYAL_KUBE_FRONT":* ]]; then
        printf '\e]7502;kube;1\a'
      else
        printf '\e]7502;kube;0\a'
      fi
    fi
    if [[ $- != *x* && ${__seyal_ps0-} == 1 && -n ${__seyal_command_key-} &&
          ${PS0-} == "$__seyal_legacy_ps0"* ]] &&
       shopt -q promptvars; then
      __seyal_report 'A;bash'
      __seyal_armed=1
    fi
    return "$__seyal_status"
  }

  if __seyal_writable PROMPT_COMMAND; then
    if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a"* ]]; then
      PROMPT_COMMAND=(__seyal_pc "${PROMPT_COMMAND[@]}" __seyal_pb)
    else
      PROMPT_COMMAND="__seyal_pc${PROMPT_COMMAND:+;$PROMPT_COMMAND}"$'\n'__seyal_pb
    fi
  fi

  if ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))) && __seyal_writable PS0; then
    __seyal_ps0=1
    # PS0 is shown after Enter, before the command runs; the arithmetic records that it did.
    # Text the system's own startup files put in PS0 (Ubuntu 26.04 adds a command substitution)
    # stays after the mark; a PS0 that no longer begins with the mark switches command capture off.
    # The arithmetic also notes HISTCMD, the number the next entry will get, as the line starts:
    # one above the last entry, which is the line's own only when bash added it.
    __seyal_legacy_ps0=$'\e]133;C;$((__seyal_h0=HISTCMD,__seyal_ran=1))\a'
    PS0=$__seyal_legacy_ps0${PS0-}
  fi
fi
