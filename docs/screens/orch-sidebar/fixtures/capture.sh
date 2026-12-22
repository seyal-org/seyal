#!/bin/sh
# usage: capture.sh before|after
S=${S:?directory holding ev/ (fixtures) and target-sidebar/ (the built seyal-term), with a private home/}
for fx in ${FX:-small big}; do for pl in sidebar rail titlebar; do
  sed "s#OUT#$S/ev/$1-$fx-$pl.png#" $S/ev/$fx-$pl.tpl.json > $S/ev/run.json
  env -i HOME=$S/home PATH=/usr/bin:/bin SHELL=/bin/sh $S/target-sidebar/debug/seyal-term --snapshot $S/ev/$1-$fx-$pl.png --size 1280x1100 --scale 2 --script $S/ev/run.json >/dev/null 2>&1
  ls $S/ev/$1-$fx-$pl.png >/dev/null 2>&1 && echo ok $1-$fx-$pl || echo MISSING $1-$fx-$pl
done; done
