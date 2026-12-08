#!/usr/bin/env bash
# Fetch the two private oracle sources of the verify phase over read-only deploy keys.
#
# Usage: bash scripts/ci-oracle-sources.sh <work-dir>   (the --work of workflow_gate.py verify)
#
# workflow_gate.py verify reads the pinned Dentate (DENTATE_SHA) from <work>/dentate-source and
# the pinned Quarks upstream (QUARKS_SHA) from <work>/quarks-source. It clones them itself only
# when they are absent, with whatever read access the host already has, and CI has none for
# private repositories. This step, right before the verify step, fetches exactly those pinned
# commits over each repository's own deploy key, passed in its own environment variable (unset or
# empty fails the run, naming the secret):
#
#   sftwrk/dentate      SEMA_ORACLE_KEY_DENTATE
#   sftwrk/omegaXiv-v3  SEMA_ORACLE_KEY_QUARKS
#
# The gate then checks out and verifies the pinned commits offline. The clones keep their https
# origin; no key, alias or URL rewrite persists in them. GitHub's host keys are pinned below
# (api.github.com/meta, ssh_keys), as in ci-submodules.sh. Keys live in a private temporary
# directory removed on exit.
set -euo pipefail

work=${1:?usage: ci-oracle-sources.sh <work-dir>}
gate="$(cd "$(dirname "$0")" && pwd)/workflow_gate.py"

keys=$(mktemp -d)
cleanup() { rm -rf "${keys:?}"; }
trap cleanup EXIT
chmod 700 "$keys"

cat > "$keys/known_hosts" <<'EOF'
github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl
github.com ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=
github.com ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQCj7ndNxQowgcQnjshcLrqPEiiphnt+VTTvDP6mHBL9j1aNUkY4Ue1gvwnGLVlOhGeYrnZaMgRK6+PKCUXaDbC7qtbW8gIkhL7aGCsOr/C56SJMy/BCZfxd1nWzAOxSDPgVsmerOBYfNqltV9/hWCqBywINIR+5dIg6JTJ72pcEpEjcYgXkE2YEFXV1JHnsKgbLWNlhScqb2UmyRkQyytRLtL+38TGxkxCflmO+5Z8CSSNY7GidjMIZ7Q4zMjA2n1nGrlTDkzwDCsw+wqFPGQA179cnfGWOWRVruj16z6XyvxvjJwbz0wQZ75XK5tKSb7FNyeIEs4TT4jk+S4dhPeAUC5y+bDYirYgM4GC7uEnztnZyaVWQ7B381AK4Qdrwt51ZqExKbQpTUNn+EjqoTwvqNj4kqx5QUCI0ThS/YkOxJCXmPUWZbhjpCg56i+2aB6CmK2JGhn57K5mj0MNdBXA4/WnwH6XoPWJzK5Nyu2zB3nAZp+S5hpQs+p1vN1/wsjk=
EOF

# The 40-hex value of NAME = '...' in workflow_gate.py, the gate's own pin.
pin() {
  sed -n "s/^$1 = '\([0-9a-f]\{40\}\)'\$/\1/p" "$gate"
}

# fetch <dir> <owner/repo> <key variable> <pin name>
fetch() {
  local dir=$work/$1 repo=$2 variable=$3 sha
  sha=$(pin "$4")
  if [ -z "$sha" ]; then
    echo "ci-oracle-sources: no $4 in $gate" >&2
    exit 1
  fi
  if [ -z "${!variable:-}" ]; then
    echo "ci-oracle-sources: $variable is empty; add the read-only deploy key of $repo as that secret" >&2
    exit 1
  fi
  if [ -e "$dir" ]; then
    echo "ci-oracle-sources: $dir exists; the gate would use it unverified, so start from a fresh work directory" >&2
    exit 1
  fi
  (umask 077 && printf '%s\n' "${!variable}" > "$keys/$1")
  git init -q "$dir"
  git -C "$dir" remote add origin "https://github.com/$repo.git"
  GIT_SSH_COMMAND="ssh -i '$keys/$1' -o IdentitiesOnly=yes -o UserKnownHostsFile='$keys/known_hosts' -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes -o BatchMode=yes" \
    git -C "$dir" fetch -q --depth 1 --no-tags "git@github.com:$repo.git" "$sha"
  git -C "$dir" cat-file -e "$sha^{commit}"
  echo "ci-oracle-sources: $repo $sha -> $dir"
}

mkdir -p "$work"
fetch dentate-source sftwrk/dentate SEMA_ORACLE_KEY_DENTATE DENTATE_SHA
fetch quarks-source sftwrk/omegaXiv-v3 SEMA_ORACLE_KEY_QUARKS QUARKS_SHA
