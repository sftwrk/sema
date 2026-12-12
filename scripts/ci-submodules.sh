#!/usr/bin/env bash
# Initialize every gitlink of a CI checkout, recursively, over read-only deploy keys.
#
# Usage: bash scripts/ci-submodules.sh [checkout-dir]   (default: the current directory)
#
# A deploy key reads exactly one repository, so each private submodule repository has its own
# key, passed in its own environment variable (unset or empty fails the run, naming the secret):
#
#   sftwrk/minimal-coding-harness       SEMA_SUBMODULE_KEY_HARNESS
#   sftwrk/sema-biological-computer     SEMA_SUBMODULE_KEY_BIOLOGICAL_COMPUTER
#   sftwrk/sema-magna-ev-digital-twin   SEMA_SUBMODULE_KEY_MAGNA_EV
#   sftwrk/sema-flymatter               SEMA_SUBMODULE_KEY_FLYMATTER
#
# Each mapped submodule gets an ssh URL on its own host alias in the repository's local
# submodule config (never --global, never an insteadOf rewrite), so a key is offered only to the
# repository it belongs to. GitHub's host keys are pinned below (api.github.com/meta, ssh_keys)
# rather than scanned at run time. Submodules on other URLs (public ones) keep their own URL.
# Keys live in a private temporary directory removed on exit. The run fails unless every gitlink,
# nested ones included, is checked out at its recorded commit. Works in Git Bash on Windows.
set -euo pipefail

root=${1:-.}
cd "$root"

work=$(mktemp -d)
cleanup() { rm -rf "${work:?}"; }
trap cleanup EXIT
chmod 700 "$work"

cat > "$work/known_hosts" <<'EOF'
github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl
github.com ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=
github.com ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQCj7ndNxQowgcQnjshcLrqPEiiphnt+VTTvDP6mHBL9j1aNUkY4Ue1gvwnGLVlOhGeYrnZaMgRK6+PKCUXaDbC7qtbW8gIkhL7aGCsOr/C56SJMy/BCZfxd1nWzAOxSDPgVsmerOBYfNqltV9/hWCqBywINIR+5dIg6JTJ72pcEpEjcYgXkE2YEFXV1JHnsKgbLWNlhScqb2UmyRkQyytRLtL+38TGxkxCflmO+5Z8CSSNY7GidjMIZ7Q4zMjA2n1nGrlTDkzwDCsw+wqFPGQA179cnfGWOWRVruj16z6XyvxvjJwbz0wQZ75XK5tKSb7FNyeIEs4TT4jk+S4dhPeAUC5y+bDYirYgM4GC7uEnztnZyaVWQ7B381AK4Qdrwt51ZqExKbQpTUNn+EjqoTwvqNj4kqx5QUCI0ThS/YkOxJCXmPUWZbhjpCg56i+2aB6CmK2JGhn57K5mj0MNdBXA4/WnwH6XoPWJzK5Nyu2zB3nAZp+S5hpQs+p1vN1/wsjk=
EOF
: > "$work/config"
export GIT_SSH_COMMAND="ssh -F '$work/config'"

# repository (owner/name) -> name of the variable holding its deploy key
key_variable() {
  case "$1" in
    sftwrk/minimal-coding-harness) echo SEMA_SUBMODULE_KEY_HARNESS ;;
    sftwrk/sema-biological-computer) echo SEMA_SUBMODULE_KEY_BIOLOGICAL_COMPUTER ;;
    sftwrk/sema-magna-ev-digital-twin) echo SEMA_SUBMODULE_KEY_MAGNA_EV ;;
    sftwrk/sema-flymatter) echo SEMA_SUBMODULE_KEY_FLYMATTER ;;
    *) return 1 ;;
  esac
}

# Prints the ssh URL for a mapped https URL, writing its key and host alias once; prints nothing
# for an unmapped URL.
ssh_url() {
  local url=$1 repo variable alias
  case "$url" in
    https://github.com/*) repo=${url#https://github.com/}; repo=${repo%/}; repo=${repo%.git} ;;
    *) return 0 ;;
  esac
  variable=$(key_variable "$repo") || return 0
  alias=sema-submodule-${repo#*/}
  if [ ! -f "$work/$alias" ]; then
    if [ -z "${!variable:-}" ]; then
      echo "ci-submodules: $variable is empty; the run has no deploy key for $repo" >&2
      return 1
    fi
    (umask 077 && printf '%s\n' "${!variable}" > "$work/$alias")
    cat >> "$work/config" <<EOF
Host $alias
  HostName github.com
  User git
  IdentityFile $work/$alias
  IdentitiesOnly yes
  HostKeyAlias github.com
  UserKnownHostsFile $work/known_hosts
  GlobalKnownHostsFile /dev/null
  StrictHostKeyChecking yes
  BatchMode yes
EOF
  fi
  echo "git@$alias:$repo.git"
}

# Initializes the gitlinks of the repository in the current directory, then theirs.
init_tree() {
  local names name url mapped path
  [ -f .gitmodules ] || return 0
  git submodule init
  names=$({ git config -f .gitmodules --name-only --get-regexp '^submodule\..*\.url$' || true; } | sed -e 's/^submodule\.//' -e 's/\.url$//')
  while IFS= read -r name; do
    [ -n "$name" ] || continue
    url=$(git config -f .gitmodules "submodule.$name.url")
    mapped=$(ssh_url "$url")
    if [ -n "$mapped" ]; then
      git config "submodule.$name.url" "$mapped"
    fi
  done <<< "$names"
  git submodule update
  while IFS= read -r name; do
    [ -n "$name" ] || continue
    path=$(git config -f .gitmodules "submodule.$name.path")
    (cd "$path" && init_tree)
  done <<< "$names"
}

init_tree

# '-' uninitialized, '+' at another commit than recorded, 'U' conflicted
incomplete=$(git submodule status --recursive | grep -E '^[-+U]' || true)
if [ -n "$incomplete" ]; then
  echo "ci-submodules: gitlinks not at their recorded commits:" >&2
  echo "$incomplete" >&2
  exit 1
fi
git submodule status --recursive
