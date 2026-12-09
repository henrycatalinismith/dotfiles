[[ -n "$ZELLIJ" ]] || return 0

autoload -Uz add-zsh-hook

# Names the focused tab after what's running in it. rename-tab targets the focused tab,
# so a command finishing in a background tab renames the tab you're looking at.
_zellij_rename_tab() {
  (zellij action rename-tab "$1" &>/dev/null &)
}

_zellij_title_precmd() {
  _zellij_rename_tab "${(%):-%1~}"
}

_zellij_title_preexec() {
  _zellij_rename_tab "${${1%% *}:t}"
}

add-zsh-hook precmd _zellij_title_precmd
add-zsh-hook preexec _zellij_title_preexec
