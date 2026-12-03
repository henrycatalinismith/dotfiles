#!/bin/sh

osascript -e 'quit app "Safari"'
while pgrep -xq Safari; do sleep 0.5; done
defaults write com.apple.Safari WebKitPreferences.tabFocusesLinks -bool true
defaults write com.apple.Safari IncludeDevelopMenu -bool true
defaults write com.apple.Safari.SandboxBroker ShowDevelopMenu -bool true
defaults write com.apple.Safari WebAutomaticSpellingCorrectionEnabled -bool false
