#!/usr/bin/env bash
# Builds slint/integration-branch of barafael/slint: upstream master, each branch below merged
# into it in order, and this script on top. Run it in any clone of Slint:
#
#   ./integration.sh        build the branch and print what it is
#   ./integration.sh push   build it, tag the old tip integration/<date>-<commit>, push both
#
# The script never resolves a conflict: when a branch stops merging, rebase that branch onto
# master (its pull request needs that anyway) and run it again. When two topics conflict with
# each other, merge the earlier into the later by hand and list that as merge/<later topic>.
# Edit the list here, on the branch; once a pull request has landed, delete its line, and merge
# its merge/* successor's own branch again without it.
set -euo pipefail

UPSTREAM=https://github.com/slint-ui/slint.git
FORK=git@github.com:barafael/slint.git
BRANCH=slint/integration-branch

TOPICS=(
    scrollbar-thumb-animation  # slint-ui/slint#14841
    text-cursor-blink-timeout  # slint-ui/slint#14855
    inline-code-padding        # slint-ui/slint#14721
    merge/edualc-text          # edualc's, no pull request: loose lists, line-height-factor, language
                               # (felintusun/slint's, whose branches are kept here as felintusun/*),
                               # with inline-code-padding merged in by hand
    fix/popup-follows-parent   # slint-ui/slint#15091
    context-menu-own-popup     # slint-ui/slint#15097
    accesskit-xplat            # accessibility with winit 0.31, which upstream turned off. Revisit once
                               # winit 0.31 is released: drop this when upstream is back on
                               # accesskit_winit (slint-ui/slint#15471)
    fix/cross-position-without-padding  # slint-ui/slint#15489
    fix/drop-size-into-wrapped-layout   # slint-ui/slint#15490
    fix/preview-capture-poll-retry      # slint-ui/slint#15491
    fix/preview-keep-failure            # slint-ui/slint#15492
)

script=$(git hash-object -w "$0")

git fetch -q --no-tags "$UPSTREAM" +refs/heads/master:refs/integration/master
git fetch -q --no-tags "$FORK" "${TOPICS[@]/*/+refs/heads/&:refs/integration/&}"
old=$(git ls-remote "$FORK" "refs/heads/$BRANCH" | cut -f1)
[ -z "$old" ] || git fetch -q --no-tags "$FORK" "+refs/heads/$BRANCH:refs/integration/old"

tip=$(git rev-parse refs/integration/master)
for topic in "${TOPICS[@]}"; do
    if ! tree=$(git merge-tree --write-tree --name-only "$tip" "refs/integration/$topic"); then
        echo "$topic does not merge (files below): rebase it onto master and run this again." >&2
        echo "$tree" | sed -n '2,/^$/p' >&2
        exit 1
    fi
    tip=$(git commit-tree "$tree" -p "$tip" -p "refs/integration/$topic" -m "Merge branch '$topic'")
done

index=$(mktemp -d)/index
GIT_INDEX_FILE=$index git read-tree "$tip"
GIT_INDEX_FILE=$index git update-index --add --cacheinfo "100755,$script,integration.sh"
tree=$(GIT_INDEX_FILE=$index git write-tree)
rm -r "$(dirname "$index")"
tip=$(git commit-tree "$tree" -p "$tip" -m "integration.sh: the script that builds this branch")

if [ -n "$old" ] && [ "$(git rev-parse "$old^{tree}")" = "$tree" ]; then
    echo "$BRANCH is up to date: $old"
    exit 0
fi
git log --oneline --first-parent "refs/integration/master~1..$tip"

if [ "${1:-}" = push ]; then
    refs=("+$tip:refs/heads/$BRANCH")
    [ -z "$old" ] || refs+=("$old:refs/tags/integration/$(date +%F)-$(git rev-parse --short "$old")")
    git push --atomic --force-with-lease="refs/heads/$BRANCH:$old" "$FORK" "${refs[@]}"
    echo "Pushed $BRANCH: $tip"
else
    echo "Built $tip; run with 'push' to publish it."
fi
