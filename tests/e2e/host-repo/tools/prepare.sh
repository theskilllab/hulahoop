#!/bin/sh
# Stands in for a repository's prepare command. $1 is the Hulahoop data
# directory's connection file, which a run's sandbox must hide.
echo prepared
if [ -e "$1" ]; then
  echo "connection file: visible"
else
  echo "connection file: hidden"
fi
