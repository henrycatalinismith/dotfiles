path=(
  "$HOME/.local/bin"
  "$HOME/.cargo/bin"
  "$HOME/.docker/bin"
  "$HOME/.dotnet/tools"
  $path
)

typeset -U path
export PATH
