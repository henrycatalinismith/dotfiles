#!/bin/sh

# dock
defaults write com.apple.dock autohide -bool true
defaults write com.apple.dock tilesize -int 42
killall Dock

# finder
defaults write com.apple.finder FXPreferredViewStyle -string Nlsv
killall Finder

# safari
osascript -e 'quit app "Safari"'
while pgrep -xq Safari; do sleep 0.5; done
defaults write com.apple.Safari WebKitPreferences.tabFocusesLinks -bool true
defaults write com.apple.Safari IncludeDevelopMenu -bool true
defaults write com.apple.Safari.SandboxBroker ShowDevelopMenu -bool true
defaults write com.apple.Safari WebAutomaticSpellingCorrectionEnabled -bool false

# trackpad
defaults write com.apple.AppleMultitouchTrackpad Clicking -bool true
defaults write com.apple.driver.AppleBluetoothMultitouch.trackpad Clicking -bool true
defaults write NSGlobalDomain com.apple.mouse.tapBehavior -int 1
defaults -currentHost write NSGlobalDomain com.apple.mouse.tapBehavior -int 1

# window manager
defaults write com.apple.WindowManager EnableTilingByEdgeDrag -bool false
defaults write com.apple.WindowManager EnableTopTilingByEdgeDrag -bool false
defaults write com.apple.WindowManager EnableTilingOptionAccelerator -bool false
defaults write com.apple.WindowManager EnableTiledWindowMargins -bool false
defaults write com.apple.WindowManager StandardHideWidgets -bool true
defaults write com.apple.WindowManager StageManagerHideWidgets -bool true

# zellij: move Close Window off cmd+w so zellij gets it
defaults write dev.zellij.Zellij NSUserKeyEquivalents -dict-add "Close Window" '@$w'
