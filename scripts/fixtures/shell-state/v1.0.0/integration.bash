# Seyal shell integration for bash. bash is started with --rcfile pointing here, so this file
# first does what a login shell would (/etc/profile, then the first user profile), then adds
# prompt marks (OSC 133) and the directory (OSC 7). The prompt text is never changed (a zero-width mark where it ends is added).
# bash 4.4 and later also mark where a command's output starts; older bash (macOS /bin/bash 3.2)
# gets prompt, status and directory marks only.
if [ -r /etc/profile ]; then . /etc/profile; fi
for __seyal_f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
  if [ -r "$__seyal_f" ]; then . "$__seyal_f"; break; fi
done
unset __seyal_f

if [[ $- == *i* && -t 1 && -z ${_SEYAL_INTEG-} ]]; then
  _SEYAL_INTEG=1
  __seyal_ran=0
  __seyal_hist=

  __seyal_uri() {
    local LC_ALL=C s=$PWD i c out=
    for ((i = 0; i < ${#s}; i++)); do
      c=${s:i:1}
      case $c in
        [a-zA-Z0-9/_.~-]) out+=$c ;;
        *) printf -v c '%%%02X' "'$c"; out+=$c ;;
      esac
    done
    __seyal_uri_out=$out
  }

  # First in PROMPT_COMMAND: $? is still the command's status here.
  __seyal_pc() {
    local ret=$?
    if [[ -z ${__seyal_ps0-} ]]; then
      # No marker from PS0 (bash before 4.4): a new history entry means a command ran.
      local h
      h=$(HISTTIMEFORMAT= builtin history 1)
      h=${h#"${h%%[![:space:]]*}"}
      h=${h%%[[:space:]]*}
      if [[ -n $h && $h != "$__seyal_hist" ]]; then __seyal_ran=1; fi
      __seyal_hist=$h
    fi
    if [[ $__seyal_ran == 1 ]]; then
      printf '\e]133;D;%d\a' "$ret"
      __seyal_ran=0
    fi
    __seyal_uri
    printf '\e]7;file://%s%s\a' "${HOSTNAME-}" "$__seyal_uri_out"
    printf '\e]133;A\a'
    return "$ret"
  }

  # Last in PROMPT_COMMAND, after the user's hooks have set PS1: the mark where the prompt ends
  # (OSC 133;B) rides in the prompt itself, as zero-width text.
  __seyal_pe=$'\\[\e]133;B\a\\]'
  __seyal_pb() {
    local ret=$?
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
    return "$ret"
  }

  if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a"* ]]; then
    PROMPT_COMMAND=(__seyal_pc "${PROMPT_COMMAND[@]}" __seyal_pb)
  else
    PROMPT_COMMAND="__seyal_pc${PROMPT_COMMAND:+;$PROMPT_COMMAND}"$'\n'"__seyal_pb"
  fi

  if ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))); then
    __seyal_ps0=1
    # PS0 is shown after Enter, before the command runs; the arithmetic records that it did.
    PS0=$'\e]133;C;$((__seyal_ran=1))\a'"${PS0-}"
  fi
fi
