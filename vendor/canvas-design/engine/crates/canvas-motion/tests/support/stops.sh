#!/bin/sh
# Stands in for a browser on a system that does not let it start its sandbox.
echo '[7:7:1223/001734.27:ERROR:bus.cc(405)] No bus.' >&2
echo '[7:7:1223/001734.57:FATAL:zygote.cc(132)] No usable sandbox. See the notes.' >&2
exit 1
