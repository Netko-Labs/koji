#!/bin/bash
# A host that is the test: what it is told goes there, and what comes back it says.
exec 3<>"/dev/tcp/127.0.0.1/$KOJI_TEST_PORT" 4<&0
cat <&4 >&3 &
exec cat <&3
