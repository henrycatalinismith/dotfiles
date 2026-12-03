# dotfiles

Personal config files for setting up new computers

## Setup

```sh
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
eval "$(/opt/homebrew/bin/brew shellenv)"
brew install chezmoi
chezmoi init --source ~/dotfiles --apply henrycatalinismith
brew bundle --file ~/dotfiles/brewfile
```

## License

[FCL](https://github.com/henrycatalinismith/dotfiles/blob/main/license)
