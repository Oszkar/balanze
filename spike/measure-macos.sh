#!/bin/zsh
# usage: measure.sh <mode eager|lazy> <run#>
set -u
S=/private/tmp/claude-501/s/784033955636/scratchpad/spike
BIN=/Users/oszkar/Development/balanze-lazy-webview/target/release/balanze
MODE=$1; RUN=$2; D=$S/run-$MODE-$RUN; rm -rf $D; mkdir -p $D/cfg $D/data $D/cache
cp $S/settings.json $D/cfg/settings.json
export BALANZE_CONFIG_DIR_OVERRIDE=$D/cfg BALANZE_DATA_DIR_OVERRIDE=$D/data BALANZE_CACHE_DIR_OVERRIDE=$D/cache BALANZE_LOG=info NO_COLOR=1
[[ $MODE == eager ]] && export BALANZE_SPIKE_EAGER=1 || unset BALANZE_SPIKE_EAGER
wk() { pgrep -f 'WebKit.framework.*XPCServices' | sort; }
mem() { # $1 label
  local new=$(comm -13 <(echo "$BEFORE") <(wk) | tr '\n' ' ')
  local args=(-p $APP); for p in ${=new}; do args+=(-p $p); done
  local out=$(footprint --noCategories -f bytes $args 2>/dev/null)
  local app=$(echo "$out" | grep "\[$APP\]" | sed -E 's/.*Footprint: ([0-9]+) B.*/\1/')
  local tot=$(echo "$out" | grep 'Summary Footprint' | sed -E 's/.*: ([0-9]+) B/\1/'); [[ -z $tot ]] && tot=$app
  local n=$(echo $new | wc -w | tr -d ' ')
  echo "$MODE,$RUN,$1,$app,$tot,$n" >> $S/results.csv
  echo "$out" > $D/footprint-$1.txt
}
BEFORE=$(wk)
$BIN 2>$D/stderr.log & APP=$!
sleep 25; mem hidden
$BIN 2>$D/second.log; sleep 4; screencapture -x $D/open.png; mem open1
sleep 10; mem open_settled
grep SPIKE $D/stderr.log | sed "s/^/$MODE,$RUN: /" >> $S/timings.txt
kill $APP; for i in {1..20}; do kill -0 $APP 2>/dev/null || break; sleep 0.5; done; kill -9 $APP 2>/dev/null; sleep 3
