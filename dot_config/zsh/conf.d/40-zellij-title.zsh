[[ -n "$ZELLIJ" ]] || return 0

autoload -Uz add-zsh-hook

_zellij_title_precmd() {
  print -Pn '\e]2;zsh: %~\a'
}

_zellij_title_preexec() {
  print -n "\e]2;${1%% *}\a"
}

add-zsh-hook precmd _zellij_title_precmd
add-zsh-hook preexec _zellij_title_preexec
