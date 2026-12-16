#!/usr/bin/env bash
# Compares the heading skeleton (the level of each `#` heading outside code
# blocks, in order) of every doc/en page with its translations.
#
# doc/ru must keep pace with doc/en (AGENTS.md): a page missing or shaped
# differently fails. doc/zh follows when the change is trivial, so there it
# only warns, as does a zh page last committed before its en page. A
# translation far smaller than its en page warns in either.
# Design notes written for developers stay English-only.
#
# Usage: tools/docs/headings.sh
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

english_only=(agent-design.md plugins-design.md)

skeleton() {
  awk '/^[[:space:]]*(```|~~~)/ { code = !code; next }
       !code && /^#+ / { match($0, /^#+/); printf "%d", RLENGTH }' "$1"
}

# A translation whose headings all follow can still have lost its body, so
# one much smaller than its en page warns, in either language. The size is
# counted in bytes, not lines: doc/zh leaves its paragraphs unwrapped, so it
# runs to a third of en's lines when whole. A whole page is 143-175% of en's
# bytes in ru (two bytes a letter) and 87-100% in zh (three bytes a
# character, fewer characters); the floors, in percent, sit well below.
# (A case, not an associative array: macOS's own bash is 3.2.)
min_size() { case $1 in ru) echo 120 ;; zh) echo 70 ;; esac; }

failed=0
report() { # level problem
  # On GitHub Actions the line becomes an annotation on the run's summary.
  if [[ -n ${GITHUB_ACTIONS:-} ]]; then
    echo "::$1::$2"
  else
    echo "$1: $2" >&2
  fi
}

for en in doc/en/*.md; do
  page=$(basename "$en")
  [[ " ${english_only[*]} " == *" $page "* ]] && continue
  want=$(skeleton "$en")
  en_size=$(wc -c <"$en")
  for lang in ru zh; do
    tr="doc/$lang/$page"
    if [[ -f $tr ]]; then
      size=$(wc -c <"$tr")
      floor=$(min_size "$lang")
      if ((size * 100 < en_size * floor)); then
        report warning "$tr is $((size * 100 / en_size))% of $en's size (under $floor%): part of it may be untranslated"
      fi
      # A zh page last committed before its en page has likely missed that
      # change. In a shallow clone (CI) every page shares one commit, so
      # nothing warns there; this is for local runs and the pre-commit hook.
      if [[ $lang == zh ]]; then
        en_time=$(git log -1 --format=%ct -- "$en")
        tr_time=$(git log -1 --format=%ct -- "$tr")
        if [[ -n $en_time && -n $tr_time ]] && ((tr_time < en_time)); then
          report warning "$tr was last committed before $en ($(git log -1 --format=%h -- "$en")): it may lag behind"
        fi
      fi
      have=$(skeleton "$tr")
      [[ $have == "$want" ]] && continue
      problem="$tr: headings differ from $en (${#want} in en, ${#have} in $lang)"
    else
      problem="$tr is missing"
    fi
    if [[ $lang == ru ]]; then
      report error "$problem"
      failed=1
    else
      report warning "$problem"
    fi
  done
done

if ((failed)); then
  echo "doc/ru must follow doc/en heading for heading" >&2
  exit 1
fi
echo "headings: doc/ru follows doc/en"
