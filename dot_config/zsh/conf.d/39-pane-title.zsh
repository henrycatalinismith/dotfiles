autoload -Uz add-zsh-hook

# Sets the terminal/pane title to the cwd via OSC 0.
_pane_title_precmd() {
  print -Pn "\e]0;%~\a"
}

add-zsh-hook precmd _pane_title_precmd
