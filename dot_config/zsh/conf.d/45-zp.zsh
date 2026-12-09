_zp() {
  local -a projects
  projects=(${ZELLIJ_CONFIG_DIR:-$HOME/.config/zellij}/layouts/*.kdl(N:t:r))
  _describe project projects
}
compdef _zp zp
