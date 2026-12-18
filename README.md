![lazier: now with slop mode!](assets/banner.jpg)

[![ci](https://github.com/maxmalkin/lazier/actions/workflows/ci.yml/badge.svg)](https://github.com/maxmalkin/lazier/actions/workflows/ci.yml)
[![release](https://img.shields.io/github/v/release/maxmalkin/lazier?color=green)](https://github.com/maxmalkin/lazier/releases)
[![crates.io](https://img.shields.io/crates/v/lazier?color=orange)](https://crates.io/crates/lazier)
[![downloads](https://img.shields.io/github/downloads/maxmalkin/lazier/total)](https://github.com/maxmalkin/lazier/releases)
[![msrv](https://img.shields.io/badge/msrv-1.88-blue)](https://www.rust-lang.org)
[![platforms](https://img.shields.io/badge/platforms-linux%20%7C%20macos%20%7C%20windows-blue)](https://github.com/maxmalkin/lazier/releases)
[![license](https://img.shields.io/github/license/maxmalkin/lazier?color=blue)](LICENSE)
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)

A fast terminal user interface for git. Rust, [ratatui](https://ratatui.rs),
and [gitoxide](https://github.com/GitoxideLabs/gitoxide).

It does the work of [lazygit](https://github.com/jesseduffield/lazygit)
with less memory and less processor time, making it much quicker to work with in larger repos.

## Speed and memory

Less is better.

| Test | | lazygit | lazier | |
|------|---|--------:|-------:|----:|
| 10 000 changed files | processor | 748 ms | **187 ms** | **~4x** |
| Refresh 12 times, 10 000 files | processor | 3477 ms | **178 ms** | **~20x** |
| Walk 300 files with diffs | processor | 1263 ms | **147 ms** | **~9x** |
| Linux kernel, 1.3M commits | scroll 2000 commits | 2196 ms | **1346 ms** | **~1.6x** |
| | peak RSS | 136 MB | **79 MB** | **~1.7x** |
| 5000-line diff | peak RSS | 27 MB | **10 MB** | **~2.7x** |
| Idle | processor | 0.3 % | **0.0 %** | — |
| Program file | | 17 MB | **3.4 MB** | **~5x** |

lazier uses less memory in every test and no processor time when you touch
no key.

A file that changes outside the program needs no walk of the whole work
tree. lazier watches the work tree and looks only at what changed, which on
the kernel repository is **150 ms** in place of **1212 ms**.

**Why it is fast.** lazygit starts a `git` process for each read and parses
the text. lazier reads the repository in its own process with gitoxide.
Worker threads do all git work, thus the screen never waits. A list shows
only the rows in view. A refresh keeps the commits that are already in
memory when HEAD did not move, and looks at the whole work tree only when
a command could have changed a file. Writes still go to the `git` command,
thus your hooks, credential helper, and GPG key continue to work.

## Install

With Rust 1.88 or later. `--locked` builds with the tested dependency
versions, thus a newer release of a dependency cannot break the install:

```sh
cargo install --locked lazier
```

Or take an archive for your platform from the
[releases page](https://github.com/maxmalkin/lazier/releases). macOS and
Linux:

```sh
tar -xzf lazier-<target>.tar.gz && sudo mv lazier /usr/local/bin/
```

Windows: unzip `lazier-x86_64-pc-windows-msvc.zip`, then put `lazier.exe` in
a directory on your `PATH`.

There are programs for macOS, Linux, and Windows, each one for the x86-64
and the ARM processor.

## Use

Run `lazier` in a git repository. Press `?` for all keys. The bar at the
bottom shows the keys for the panel in focus.

| Key | Goes to |
|-----|---------|
| `1` `2` `3` `4` `5` | Status, Files, Branches, Commits, Stash |
| `0` | Diff |
| `W` | Worktrees |
| `@` | Command log: each command, its result, and its time |

## Slop mode

Slop mode is a full screen to watch many coding agents at once. Each agent
works in its own git worktree. Run:

```sh
lazier --slop
```

This needs lazier 1.0.0 or later. An older version takes `--slop` for a folder
name and stops with `os error 2`. Update it with `cargo install --locked lazier`,
or take the newest archive from the
[releases page](https://github.com/maxmalkin/lazier/releases).

Without `--slop`, lazier opens the normal view. Slop mode lands worktrees on
the default branch of `origin`. If there is none, it uses `main`, then
`master`.

The board lists every worktree. The ones that need you come first. For each
one you see what it changed, its diff, and which files clash with another
worktree or with the base branch. The mouse works too: click a panel or a row,
and scroll with the wheel.

The grid shows up to six worktrees side by side, each with its state, its
changed files, and its live diff. Mark the worktrees you want with `space`,
then press `g`. With no marks it shows all of them, the ones that need you
first. When an agent has its hook installed, its tile follows the file that the
agent edits, until you pick one with `J` and `K`.

| Key | Does |
|-----|------|
| `j` `k` | Move between worktrees |
| `enter` | Focus: one worktree in detail |
| `g` | Grid: worktrees side by side |
| `space` | Mark a worktree for the grid, `esc` clears the marks |
| `L` | Land screen: land finished branches in order |
| `a` | Agents screen: how each agent reports, and the hook status |
| `J` `K` | Pick a file |
| `t` | Go to the agent terminal (in tmux) |
| `l` | Land the worktree |
| `r` | Rebase it onto the base |
| `R` | Rebase every worktree that is behind |
| `b` | Copy a brief for the agent (Focus screen) |
| `y` | Copy the brief (Land screen) |
| `s` | Send the brief to the agent pane (Land screen, in tmux) |
| `n` | New worktree (in tmux it opens a window, and runs the command in `LAZIER_AGENT` there) |
| `d` | Remove the worktree |
| `?` | All keys |
| `q` | Quit |

lazier knows what an agent does when the agent tells it. Without that, it
guesses from file changes. There are three ways:

```sh
lazier hook install claude
lazier hook install codex
lazier hook install gemini
lazier report waiting "need a decision"
lazier run -- aider
```

`lazier hook install <agent>` writes the hooks into the settings of that
agent. `lazier report` lets any script or agent say its state. `lazier run --`
runs any command and notes when it starts and ends.

An agent that shows as working, but sends nothing for 15 minutes and changes
no file, shows as idle. Then you can land, rebase, or remove its worktree. To
clear a stuck state at once, run `lazier report done` in that worktree.

## Features

- **stage** by file, directory, hunk, or single line
- **commit**, **amend**, **reword**, **revert**, **cherry-pick**, **fixup**
- **absorb**: send each staged change back to the commit that wrote it
- **split** one commit into several
- **interactive rebase**, and **rebase onto** another branch
- **bisect**
- **branches**: check out, make, delete, rename, merge
- **stash**: all, untracked too, staged only, or one file
- **tags**: make and push
- **worktrees**
- **submodules**
- **reflog**, to go back to where HEAD has been
- **blame**
- take **ours** or **theirs** in a conflict
- **commit graph**, with a full-screen view
- **word-level diff**
- **file tree**, with directories you can fold
- **mark several files**, thus the next key works on each one
- **search** the commit messages
- **ignore** a file, for everybody or for yourself
- **push**, **pull**, **fetch**, and a **force push** with a lease
- **fetch in the background**, on a timer
- **command log**, with the result and the time of each command
- **run a command line** through your shell
- **mouse** and **keyboard**
