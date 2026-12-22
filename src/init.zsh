# Evaluate before other interactive setup in .zshrc.
[[ -o interactive && -z ${_AS_LOADED-} ]] || return 0
typeset -g _AS_LOADED=1 _AS_TOKEN=${LMSUGGEST_PTY-}
unset LMSUGGEST_PTY
zmodload zsh/net/socket && zmodload zsh/system && zmodload zsh/parameter || return 0
autoload -Uz add-zle-hook-widget
# Never hide a native pane's foreground job behind a second PTY on probe failure.
typeset -g _AS_PANE='' _AS_BOUNDARY='' _AS_PANE_READ=unmeasured
if [[ -z $_AS_TOKEN && -t 0 && -t 1 && -z ${ZSH_EXECUTION_STRING-} && ${LMSUGGEST_NO_PTY-} != 1 ]]; then
  if [[ ${LMSUGGEST_NO_PTY-} == 0 ]]; then
    _AS_PANE=wrap
  elif [[ -n ${TMUX-} ]]; then
    _AS_PANE=tmux
  elif [[ ${HERDR_ENV-} == 1 ]]; then
    _AS_PANE=herdr
  elif [[ -n ${HC_TERMINAL_ID-} || -n ${HC_TERMINAL_SOCKET-} ]]; then
    _AS_PANE=hc
  elif [[ -n ${KITTY_WINDOW_ID-} || $TERM == xterm-kitty ]]; then
    _AS_PANE=kitty
  elif [[ -n ${WEZTERM_PANE-} || ${TERM_PROGRAM-} == WezTerm ]]; then
    _AS_PANE=wezterm
  else
    _AS_PANE=wrap
  fi
fi
typeset -g _AS_CAPTURE=${_AS_PANE:-off}
[[ -z $_AS_TOKEN && $_AS_CAPTURE != wrap ]] || _AS_CAPTURE=pty
if [[ $_AS_PANE == wrap ]]; then
  _AS_PANE=''
  typeset -g _as_login=0
  [[ -o login ]] && _as_login=1
  LMSUGGEST_LOGIN=$_as_login LMSUGGEST_ZSH=$commands[zsh] command lmsuggest wrap
  _as_exit=$?
  (( _as_exit == 125 )) || exit $_as_exit
elif [[ -n $_AS_PANE ]]; then
  command lmsuggest pane "$_AS_PANE" 2>/dev/null || _AS_PANE=''
fi

typeset -g _AS_SOCKET _AS_FD _AS_SESSION="$$-$RANDOM-$RANDOM" _AS_CMD='' _AS_CWD='' _AS_PREFIX='' _AS_READ=''
typeset -gi _AS_ID=0 _AS_SEQ=0 _AS_PAUSED=0 _AS_WINDOW=0 _AS_POS=0 _AS_DIRTY=1
typeset -ga _AS_LINES _AS_INFO _AS_SOURCE _AS_VIEWS
typeset -gi _AS_TRACK=0 _AS_COUNT=0 _AS_ABANDON=0
typeset -g _AS_ORIGIN=typed
typeset -g _AS_STARTED='' _AS_ACCEPTED='' _AS_ACCEPT_ID='' _AS_KIND=''
if [[ ${LMSUGGEST_STATS-0} == 1 ]] && zmodload zsh/datetime; then _AS_TRACK=1; fi
_AS_SOCKET=$(command lmsuggest start 2>/dev/null) || return 0

_as_send() {
  [[ -n $_AS_FD ]] || return 0
  local IFS=$'\t'
  print -r -u $_AS_FD -- "$*" 2>/dev/null || _as_disconnect
}
_as_disconnect() {
  if [[ -n $_AS_FD ]]; then
    zle -F $_AS_FD 2>/dev/null
    exec {_AS_FD}>&-
    _AS_FD=''
  fi
  _AS_READ=''
}
_as_connect() {
  local REPLY h=${HISTFILE-}
  zsocket "$_AS_SOCKET" 2>/dev/null || return 1
  _AS_FD=$REPLY
  # Never import a history file whose exclusion rules cannot be replayed.
  [[ -z ${HISTORY_IGNORE-}${LMSUGGEST_PRIVATE_COMMANDS-} && $h != *[[:cntrl:]]* ]] || h=''
  _as_send @PROTOCOL@ $_AS_SESSION "$h" "$1" "$2"
  [[ -z ${LMSUGGEST_WORK-} ]] || _as_send work $_AS_SESSION "$LMSUGGEST_WORK"
  zle -Fw $_AS_FD .lmsuggest-read
}
# Inspect lexical command positions only. Never expand parameters or run substitutions.
_as_public_commands() {
  setopt localoptions extendedglob
  local -a words skip
  skip=( "${(@Q)${(z)LMSUGGEST_PRIVATE_COMMANDS}}" )
  words=( ${(z)1} )
  local raw cmd wrapper='' previous=''
  local -i i expect=1 expansions=0 operand=0
  for (( i=1; i <= $#words; ++i )); do
    raw=$words[i]
    case $raw in
      '|'|'|&'|'||'|'&&'|';'|'&'|'('|'{' ) expect=1 operand=0 wrapper='' previous=''; continue;;
    esac
    (( expect )) || continue
    # Zsh splits a leading redirection (including its fd) from its target.
    if [[ $raw == ([0-9]#|'&')('>'|'<')* ]]; then
      (( ++i ))
      continue
    fi
    # Redirections can occur between an option and its operand.
    if (( operand )); then operand=0; continue; fi
    cmd=${(Q)raw}
    if [[ $wrapper == (sudo|env|assignments) && $cmd == [A-Za-z_]*=* ]]; then continue; fi
    if [[ -n $wrapper && $cmd == -- ]]; then
      if [[ $wrapper == (sudo|env) ]]; then wrapper=assignments; else wrapper=''; fi
      continue
    fi
    if [[ $wrapper == env ]]; then
      case $cmd in
        -[i0v]#[uCa]|--unset|--chdir|--argv0) operand=1; continue;;
        -[i0v]#S*|--split-string|--split-string=*) return 1;;
        -*|*=*) continue;;
      esac
    elif [[ $wrapper == sudo && $cmd == -* ]]; then
      case $cmd in
        -[ABbEHiknNPSs]#[CDgpRrTtuU]|--chdir|--chroot|--close-from|--command-timeout|--group|--other-user|--prompt|--role|--type|--user)
          operand=1;;
        -[ABbEHiknNPSs]##|-[ABbEHiknNPSs]#[CDgpRrTtuU]?*|--*=*|--askpass|--background|--bell|--login|--non-interactive|--preserve-env|--preserve-groups|--reset-timestamp|--set-home|--stdin) ;;
        *) return 1;;
      esac
      continue
    elif [[ $wrapper == time && $cmd == -* ]]; then
      case $cmd in
        -[apqv]#[fo]|--format|--output) operand=1;;
        -[apqv]##|-[apqv]#[fo]?*|--format=*|--output=*|--append|--portability|--quiet|--verbose) ;;
        *) return 1;;
      esac
      continue
    elif [[ $wrapper == command && $cmd == -* ]]; then
      [[ $cmd != -*[vV]* ]] || expect=0
      continue
    fi
    [[ $raw != [A-Za-z_]*=* && $raw != '!' ]] || continue
    (( ! ${skip[(Ie)$cmd]} && ! ${skip[(Ie)${cmd:t}]} )) || return 1
    if [[ $raw == "$cmd" && $cmd != "$previous" && -n ${aliases[$cmd]-} ]]; then
      (( ++expansions <= 32 )) || return 1
      words[i,i]=( ${(z)aliases[$cmd]} )
      previous=$cmd
      (( --i ))
      continue
    fi
    case ${cmd:t} in
      command|env|sudo|time) wrapper=${cmd:t};;
      *) expect=0;;
    esac
  done
  return 0
}
_as_allowed() {
  (( !_AS_PAUSED && ${#1} <= 4096 )) || return 1
  [[ $1 != [[:space:]]* && $1 != *[[:cntrl:]]* && $PWD != *[[:cntrl:]]* ]] || return 1
  [[ -z ${HISTORY_IGNORE-} || $1 != ${~HISTORY_IGNORE} ]] || return 1
  [[ $1 != [A-Za-z_]*=* || ${1%%=*} == *' '* ]] || return 1
  [[ -z ${LMSUGGEST_PRIVATE_COMMANDS-} ]] || _as_public_commands "$1" || return 1
  case ${1:l} in
    lmsuggest-*|*password*|*passwd*|*secret*|*token*|*credential*|*passphrase*|*authorization*|*api_key*|*api-key*|*'bearer '*|*'private key'*|*'://'*':'*'@'*|export\ *) return 1;;
  esac
  return 0
}
_as_marker() { printf '\e]777;%s;%s;%s;%s\a' "$_AS_TOKEN" "$1" "$_AS_SESSION" "$_AS_SEQ" > /dev/tty; }
_as_snapshot() {
  # Don't make a capture helper the pane's foreground job, even briefly.
  setopt localoptions nomonitor
  command lmsuggest pane "$_AS_PANE" "$@" 2>/dev/null
}
_as_check_edit() {
  [[ -n $_AS_ACCEPTED ]] || return 0
  # Finishing a partially accepted command is not a correction to its prefix.
  if [[ $1 != "$_AS_ACCEPTED" && ( $_AS_KIND == full || $1 != "$_AS_ACCEPTED"* ) ]]; then
    _AS_ORIGIN=edited
    if [[ -n $_AS_ACCEPT_ID ]]; then
      # Estimate one contiguous edit; never send the intermediate buffers.
      local after=$1
      local -i left=1 old=${#_AS_ACCEPTED} new=${#after}
      while (( left <= old && left <= new )) && [[ $_AS_ACCEPTED[left] == "$after[left]" ]]; do (( ++left )); done
      while (( old >= left && new >= left )) && [[ $_AS_ACCEPTED[old] == "$after[new]" ]]; do
        (( --old, --new ))
      done
      _as_send action $_AS_SESSION $_AS_ACCEPT_ID edited "$(( old + new - 2*left + 2 ))"
    fi
  fi
  _AS_ACCEPT_ID='' _AS_ACCEPTED=''
}
_as_taken() {
  _as_check_edit "$BUFFER"
  [[ $_AS_ORIGIN == edited ]] || _AS_ORIGIN=accepted
  _AS_ACCEPTED=$1 _AS_KIND=$2
  _AS_ACCEPT_ID=${_AS_VIEWS[_AS_POS]-}
  [[ -n $_AS_ACCEPT_ID ]] || return 0
  _as_send action $_AS_SESSION $_AS_ACCEPT_ID "$2" "$(( ${#1} - ${#BUFFER} ))"
}
_as_learning_allowed() {
  local word
  for word in ${(z)1}; do
    word=${(Q)word}
    case $word in
      *'&'*|*';'*|*'|'*|*'$('*|*'`'*|*'.env'*|*'.ssh'*|*'id_rsa'*|*'id_ed25519'*) return 1;;
    esac
    case ${word:t} in
      @SSH_TOOLS@|sudo|su|doas|login|*sh|env|printenv|set|read|fc|history|less|more|man|vim|vi|nvim|emacs|nano|top|htop|tmux|screen|gpg|pass|op|vault) return 1;;
    esac
  done
  return 0
}
_as_before() {
  _AS_CMD='' _AS_ABANDON=0 _AS_BOUNDARY=''
  # Never capture inspector output or export the PTY token.
  if [[ $3 == 'lmsuggest why' || $3 == 'lmsuggest doctor' ]]; then
    (( _AS_TRACK && !_AS_PAUSED )) && _as_send abandon $_AS_SESSION
    export LMSUGGEST_SESSION=$_AS_SESSION
    if [[ $3 == 'lmsuggest doctor' ]]; then
      local active=0
      [[ -n $_AS_TOKEN || -n $_AS_PANE ]] && active=1
      export LMSUGGEST_DOCTOR="$_AS_PAUSED:$_AS_TRACK:$_AS_CAPTURE:$active:$_AS_PANE_READ"
    fi
    return 0
  fi
  [[ -n $_AS_FD && -n $1 ]] || return 0
  if ! _as_allowed "$1" || ! _as_allowed "$3"; then
    (( _AS_PAUSED )) || _as_send gap $_AS_SESSION
    return 0
  fi
  _as_check_edit "$1"
  _AS_CWD=${PWD:P}
  [[ $_AS_CWD != *[[:cntrl:]]* ]] || { _as_send gap $_AS_SESSION; return 0; }
  _AS_CMD=$1 _AS_PREPARE=0
  (( ++_AS_SEQ ))
  # Register history-only executions too, so clear can invalidate their finish.
  if ! _as_learning_allowed "$3"; then
    # A plain editor invocation can supply a filename, never screen content.
    local -a args
    args=( ${(z)3} )
    if [[ $_AS_ORIGIN == typed && $#args == 2 && ${args[1]:t} == (vim|vi|nvim|nano|emacs) &&
          ${(Q)args[2]} != [-+]* ]] && _as_learning_allowed "$args[2]"; then
      _as_send begin $_AS_SESSION $_AS_SEQ transfer
    else
      _as_send begin $_AS_SESSION $_AS_SEQ history
    fi
    return 0
  fi
  local mode=eligible
  [[ $1 != lmsuggest\ * ]] || mode=history
  _as_send begin $_AS_SESSION $_AS_SEQ $mode
  [[ ${LMSUGGEST_LOOKAHEAD-0} != 1 ]] || _AS_PREPARE=1
  [[ -n $_AS_TOKEN || -n $_AS_PANE ]] || return 0
  if [[ -n $_AS_PANE ]]; then
    if ! _AS_BOUNDARY=$(_as_snapshot begin <<< "$_AS_CMD"); then
      _AS_BOUNDARY='' _AS_PANE_READ=failed
    elif [[ -z $_AS_BOUNDARY ]]; then
      _AS_PANE_READ=no-output-or-boundary
    fi
  else
    _as_marker start && _AS_WINDOW=1
  fi
  return 0
}
_as_after() {
  local rc=$?
  unset LMSUGGEST_SESSION LMSUGGEST_DOCTOR
  if (( _AS_WINDOW )); then _as_marker end; _AS_WINDOW=0; fi
  if [[ -n $_AS_CMD ]] && (( !_AS_PAUSED )); then
    if [[ -n $_AS_BOUNDARY ]]; then
      local result
      if ! result=$(_as_snapshot end-read "$_AS_BOUNDARY" "$_AS_SESSION" "$_AS_SEQ"); then
        _AS_PANE_READ=failed
      elif [[ $result == ok ]]; then
        _AS_PANE_READ=ok
      else
        _AS_PANE_READ=no-output-or-boundary
      fi
    fi
    _as_send finish $_AS_SESSION $_AS_SEQ "$_AS_CWD" "$rc" "$_AS_CMD" $_AS_ORIGIN "$_AS_ORIGINAL" "$_AS_BASELINE" "$_AS_EDIT_PREFIX" "$_AS_PREPARE"
  fi
  _AS_CMD='' _AS_BOUNDARY=''
  return 0
}
_as_clear() {
  (( ++_AS_ID ))
  _AS_MANUAL=0 _AS_REVISION=0
  _as_reset_choices
}
_as_reset_choices() {
  _AS_LINES=() _AS_INFO=() _AS_SOURCE=() _AS_POS=0 _AS_AUTO='' POSTDISPLAY=''
  (( _AS_TRACK )) && _AS_VIEWS=()
  region_highlight=( ${region_highlight:#*memo=lmsuggest} )
}
_as_current_policy() {
  [[ $PWD == "$_AS_PWD" && ${_AS_IGNORE-} == "${HISTORY_IGNORE-}" &&
     ${_AS_PRIVATE-} == "${LMSUGGEST_PRIVATE_COMMANDS-}" ]] && return 0
  _as_clear
  _AS_DIRTY=1
  return 1
}
_as_show() {
  (( _AS_POS )) && _as_current_policy || return 0
  region_highlight=( ${region_highlight:#*memo=lmsuggest} )
  POSTDISPLAY=${_AS_LINES[_AS_POS]#"$BUFFER"}
  region_highlight+=("P ${#BUFFER} $(( ${#BUFFER} + ${#POSTDISPLAY} )) fg=8 memo=lmsuggest")
  if (( _AS_TRACK && !_AS_PAUSED )) && [[ -z ${_AS_VIEWS[_AS_POS]-} ]] && _as_allowed "$_AS_LINES[_AS_POS]"; then
    _AS_VIEWS[_AS_POS]=$_AS_COUNT
    (( ++_AS_COUNT ))
    local -i elapsed=$(( (EPOCHREALTIME - _AS_STARTED) * 1000000 ))
    _as_send shown $_AS_SESSION "${_AS_SOURCE[_AS_POS]%%:*}" "$elapsed"
  fi
}
# A widget can return to the same logical path via a retargeted symlink.
# Keep _AS_CWD intact until the executing command's finish event.
_as_chpwd() { _AS_PWD=''; }
_as_refresh() {
  # Coalesce a paste or queued burst. Never display a stale suffix mid-edit.
  if (( PENDING || KEYS_QUEUED_COUNT )); then
    (( _AS_DIRTY )) || _as_clear
    _AS_DIRTY=1
    return 0
  fi
  if [[ $PWD != "$_AS_PWD" ]]; then
    _AS_PWD=$PWD _AS_CWD=${PWD:P}
    _AS_DIRTY=1
  fi
  if (( _AS_DIRTY )) || [[ $BUFFER != $_AS_PREFIX || $CURSOR != ${_AS_CURSOR-} ]]; then
    _as_clear
    _AS_DIRTY=0 _AS_CURSOR=$CURSOR _AS_ABANDON=0
    # Moving the cursor cancels prediction, not the public line's statistics.
    if (( CURSOR == ${#BUFFER} || _AS_TRACK )) && [[ $_AS_CWD != *[[:cntrl:]]* ]] && _as_allowed "$BUFFER"; then
      _AS_ABANDON=1
    fi
    if (( _AS_ABANDON && CURSOR == ${#BUFFER} )); then
      _AS_IGNORE=${HISTORY_IGNORE-} _AS_PRIVATE=${LMSUGGEST_PRIVATE_COMMANDS-}
      (( _AS_TRACK )) && _AS_STARTED=$EPOCHREALTIME
      local request=predict
      [[ ${LMSUGGEST_SELECT-0} != 1 ]] || request=predict-select
      [[ -z $_AS_IGNORE$_AS_PRIVATE ]] || request+=-filter
      _as_send "$request" $_AS_SESSION $_AS_ID "$_AS_CWD" "$BUFFER"
    elif (( _AS_ABANDON )) && [[ $BUFFER != "$_AS_PREFIX" ]]; then
      # A mid-line edit needs the daemon's privacy check, not a prediction.
      _as_send cancel $_AS_SESSION "$BUFFER"
    else
      _as_send cancel $_AS_SESSION
    fi
    if (( _AS_ABANDON )); then _AS_PREFIX=$BUFFER; else _AS_PREFIX=''; fi
  fi
  _as_show
}
typeset -g _AS_ALIASES='' _AS_COMMANDS=''
_as_sync_names() {
  # Zsh rebuilds its command table on PATH changes and rehash. Compare only
  # names, once per prompt, and never split a name at the IPC size limit.
  local a='' c=''
  if (( !_AS_PAUSED )); then
    a=${(j: :)${(k)aliases:#*[^[:graph:]]*}}
    c=${(j: :)${(k)commands:#*[^[:graph:]]*}}
  fi
  [[ -n $_AS_FD && $a == "$_AS_ALIASES" && $c == "$_AS_COMMANDS" ]] && return 0
  _AS_ALIASES=$a _AS_COMMANDS=$c
  # Leave room for the greeting and history path even with four-byte UTF-8.
  local -i size=$(( ${#a} + ${#c} )) start=1
  if [[ -z $_AS_FD ]]; then
    if (( size <= 30000 )); then
      _as_connect "$a" "$c"
      return
    fi
    _as_connect '' '' || return 1
  fi
  while (( ${#a} >= start+15000 || ${#c} >= start+15000 )); do
    _as_send names-part "${a[start,start+14999]}" "${c[start,start+14999]}"
    (( start += 15000 ))
  done
  _as_send names "${a[start,-1]}" "${c[start,-1]}"
}
_as_init() {
  _AS_PWD=$PWD _AS_CWD=${PWD:P}
  _AS_ORIGIN=typed _AS_ORIGINAL='' _AS_BASELINE='' _AS_EDIT_PREFIX='' _AS_ACCEPT_ID='' _AS_ACCEPTED=''
  _as_sync_names || return 0
  _as_send line-init $_AS_SESSION
  if (( _AS_TRACK && !_AS_PAUSED )); then
    # Ctrl+C skips line-finish and preexec. Only flush an eligible last buffer.
    (( _AS_ABANDON )) && _as_send abandon $_AS_SESSION
    _AS_COUNT=0 _AS_ABANDON=0
    local policy=control
    if [[ ${LMSUGGEST_LOOKAHEAD-0} == 1 ]]; then
      policy=lookahead
      [[ ${LMSUGGEST_SELECT-0} == 1 ]] && policy=both
    elif [[ ${LMSUGGEST_SELECT-0} == 1 ]]; then
      policy=selection
    fi
    _as_send track $_AS_SESSION "$policy"
  fi
  _AS_DIRTY=1
  _as_refresh
}
_as_finish() { _as_clear; _as_send cancel $_AS_SESSION; }
_as_end_line() {
  _AS_ABANDON=0
  if (( _AS_TRACK && !_AS_PAUSED )) && [[ -z $BUFFER ]]; then _as_send abandon $_AS_SESSION; fi
  _as_finish
  _AS_PREFIX=''
}
_as_read() {
  local part line value selected
  local -a prior views
  local -i index
  if [[ -n ${2-} ]] || ! sysread -i $1 -s 32768 part; then _as_disconnect; _as_clear; return 0; fi
  _AS_READ+=$part
  local -a f
  local -i j
  while [[ $_AS_READ == *$'\n'* ]]; do
    line=${_AS_READ%%$'\n'*} _AS_READ=${_AS_READ#*$'\n'}
    f=("${(@ps:\t:)line}")
    if [[ $f[1] == reset ]]; then
      _as_clear
      _AS_ACCEPT_ID='' _AS_ORIGINAL='' _AS_BASELINE='' _AS_EDIT_PREFIX=''
      continue
    fi
    [[ $f[2] == $_AS_ID && $BUFFER == $_AS_PREFIX && $PWD == "$_AS_PWD" ]] || continue
    # A batch sent before our latest cycle is superseded by the reconciled list.
    [[ $f[4] == $_AS_MANUAL ]] || continue
    if [[ $f[1] == filter ]]; then
      local -a allowed=()
      for (( j=6; j <= $#f; ++j )); do
        if (( $#allowed >= 3 )); then
          (( _AS_MANUAL )) || break
          [[ $f[j] == "${_AS_LINES[_AS_POS]-}" ]] || continue
        fi
        _as_allowed "$f[j]" && allowed+=("$f[j]")
      done
      _as_send filtered $_AS_SESSION $_AS_ID "$f[5]" "${allowed[@]}"
      continue
    fi
    _AS_REVISION=$f[5]
    case $f[1] in
      result|tie|clear)
        selected=${_AS_LINES[_AS_POS]-}
        if (( _AS_TRACK )); then
          prior=("${_AS_LINES[@]}")
          views=("${_AS_VIEWS[@]}")
        fi
        _as_reset_choices
        ;;
      append) ;;
      *) continue ;;
    esac
    for (( j=6; j+2 <= $#f && $#_AS_LINES < 3; j+=3 )); do
      value=$f[j]
      [[ $value == "$BUFFER"?* ]] || continue
      _as_allowed "$value" || continue
      (( ${_AS_LINES[(Ie)$value]} )) && continue
      if (( ! $#_AS_LINES )) && [[ $f[1] != tie ]]; then
        _AS_POS=1 _AS_AUTO=$value
      fi
      _AS_LINES+=("$value") _AS_INFO+=("$f[j+1] · $f[3] µs") _AS_SOURCE+=("$f[j+2]")
    done
    if [[ $f[1] == append ]] || (( $#_AS_LINES * 3 < $#f - 5 )); then
      _as_send visible $_AS_SESSION $_AS_ID $_AS_REVISION "${_AS_LINES[@]}"
    fi
    if [[ $f[1] != append ]]; then
      if (( _AS_TRACK )); then
        for (( j=1; j <= $#_AS_LINES; ++j )); do
          index=${prior[(Ie)$_AS_LINES[j]]}
          (( index )) && _AS_VIEWS[j]=${views[index]-}
        done
      fi
      # A manual choice follows the command, not its position in a refreshed list.
      if (( _AS_MANUAL )); then
        _AS_POS=${_AS_LINES[(Ie)$selected]}
        if (( ! _AS_POS && $#_AS_LINES )) && [[ $f[1] == result ]]; then
          _AS_AUTO=''
          _as_send defer $_AS_SESSION $_AS_ID
        fi
      fi
    fi
  done
  _as_show
  zle -R
}
_as_accept() {
  (( _AS_POS )) || { zle .forward-char; return; }
  _as_current_policy || return 0
  if [[ $_AS_ORIGIN == typed ]] && (( $#_AS_LINES == 2 )) &&
      _as_allowed "$_AS_LINES[1]" && _as_allowed "$_AS_LINES[2]" &&
      _as_learning_allowed "$_AS_LINES[1]" && _as_learning_allowed "$_AS_LINES[2]"; then
    _as_send compare $_AS_SESSION $_AS_ID $_AS_REVISION "$_AS_LINES[_AS_POS]"
  fi
  _as_taken "$_AS_LINES[_AS_POS]" full
  BUFFER=$_AS_LINES[_AS_POS] CURSOR=${#BUFFER}
  _AS_ORIGINAL=''
  if [[ ${_AS_SOURCE[_AS_POS]##*[:/]} != personal ]] && _as_allowed "$BUFFER"; then
    _AS_ORIGINAL=$BUFFER _AS_BASELINE=$_AS_AUTO _AS_EDIT_PREFIX=$_AS_PREFIX
  fi
  _as_clear
}
_as_word() {
  (( _AS_POS )) || { zle .forward-word; return; }
  _as_current_policy || return 0
  local word token line=$_AS_LINES[_AS_POS] rest=$_AS_LINES[_AS_POS]
  local -i end=0
  for token in ${(z)line}; do
    rest=${rest#"${rest%%[![:space:]]*}"}
    [[ $rest == "$token"* ]] || return 1
    rest=${rest#"$token"}
    end=$(( $#line - $#rest ))
    (( end > $#BUFFER )) && break
  done
  [[ -n $rest ]] || { _as_accept; return; }
  word=$line[$(( $#BUFFER + 1 )),$end]
  _AS_ORIGINAL=''
  _as_taken "$BUFFER$word" partial
  BUFFER+=$word
  CURSOR=${#BUFFER}
}
_as_reject() {
  if (( _AS_POS )); then _as_current_policy || return 0; fi
  if (( _AS_POS && _AS_TRACK )) && [[ -n ${_AS_VIEWS[_AS_POS]-} ]]; then
    _as_send action $_AS_SESSION $_AS_VIEWS[_AS_POS] reject 0
  fi
  (( _AS_POS )) && _as_send feedback $_AS_SESSION $_AS_ID reject "$_AS_LINES[_AS_POS]"
  _as_finish
  [[ $KEYMAP == viins ]] && zle .vi-cmd-mode
  return 0
}
_as_more() {
  (( ! _AS_PAUSED && CURSOR == ${#BUFFER} && $#_AS_LINES < 3 )) &&
    [[ $BUFFER == $_AS_PREFIX && $PWD == "$_AS_PWD" ]] && _as_allowed "$BUFFER" &&
    _as_send more $_AS_SESSION $_AS_ID
  return 0
}
_as_cycle() {
  (( $#_AS_LINES )) || return 0
  _as_current_policy || return 0
  _AS_POS=$(( _AS_POS % $#_AS_LINES + 1 ))
  (( ++_AS_MANUAL ))
  _as_send select $_AS_SESSION $_AS_ID $_AS_REVISION "$_AS_LINES[_AS_POS]"
  (( _AS_TRACK )) && _AS_STARTED=$EPOCHREALTIME
  _as_show
  if (( _AS_TRACK )) && [[ -n ${_AS_VIEWS[_AS_POS]-} ]]; then
    _as_send action $_AS_SESSION $_AS_VIEWS[_AS_POS] cycle 0
  fi
}
lmsuggest-pause() { _AS_PAUSED=1 _AS_CMD=''; _as_send pause $_AS_SESSION; }
lmsuggest-resume() { _AS_PAUSED=0 _AS_DIRTY=1; }
lmsuggest-explain() { zle -M "${_AS_INFO[_AS_POS]:-No suggestion}"; }
_as_exit_hook() {
  [[ -n $_AS_FD ]] || return 0
  _as_send bye $_AS_SESSION
  # Let the daemon drain prior finish events, but never hang on a dead daemon.
  local part
  while [[ -n $_AS_FD ]] && sysread -t 0.25 -i $_AS_FD part 2>/dev/null; do
    [[ $part == *$'bye\n' ]] && break
  done
  return 0
}
# Install after .zshrc so plugins that wrap every widget don't re-highlight
# both the redraw hook and its callback on each queued keystroke.
_as_install_redraw() {
  precmd_functions=(${precmd_functions:#_as_install_redraw})
  if (( ! ${+_ZSH_AUTOSUGGEST_DISABLED} )) &&
     [[ ${precmd_functions[(Ie)_zsh_autosuggest_start]} != 0 ||
        ${widgets[self-insert]} == user:_zsh_autosuggest_bound_* ]]; then
    print -ru2 -- 'lmsuggest: disable zsh-autosuggestions to avoid conflicting suggestions.'
  fi
  if (( ${+widgets[zle-line-pre-redraw]} )); then
    add-zle-hook-widget line-pre-redraw _as_refresh
  else
    zle -N zle-line-pre-redraw _as_refresh
  fi
}
chpwd_functions+=(_as_chpwd)
preexec_functions+=(_as_before)
precmd_functions=(_as_after _as_install_redraw $precmd_functions)
zshexit_functions+=(_as_exit_hook)
zle -N .lmsuggest-read _as_read
for _as_fn in _as_accept _as_word _as_reject _as_cycle _as_more lmsuggest-explain; do zle -N $_as_fn; done
unset _as_fn
add-zle-hook-widget line-init _as_init
add-zle-hook-widget line-finish _as_end_line
bindkey '^[[C' _as_accept
bindkey '^[OC' _as_accept
bindkey '^[[1;5C' _as_word
bindkey '^[' _as_reject
bindkey '^X^N' _as_cycle
bindkey '^X^L' _as_more
bindkey '^X^E' lmsuggest-explain
