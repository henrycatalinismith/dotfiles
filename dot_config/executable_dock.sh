#!/bin/sh

defaults write com.apple.dock autohide -bool true
defaults write com.apple.dock tilesize -int 42
killall Dock
