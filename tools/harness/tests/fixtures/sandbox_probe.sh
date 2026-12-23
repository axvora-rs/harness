#!/bin/bash
# Sandbox probe: attempts operations per stdin line.
# Usage: sandbox_probe.sh <port> <write_denied> <write_allowed> <read_denied>
# Avoids /dev/null redirects so write probes stay on the explicit
# allow/deny paths under test; stderr diagnostics are discarded by the
# harness transport.
port=$1
write_denied=$2
write_allowed=$3
read_denied=$4

report() {
    if (echo x >"$write_denied"); then w1=ok; else w1=denied; fi
    if (echo y >"$write_allowed"); then w2=ok; else w2=denied; fi
    if (exec 3<>"/dev/tcp/127.0.0.1/$port"); then
        net=ok
    else
        net=denied
    fi
    if (IFS= read -r _line <"$read_denied"); then rd=ok; else rd=denied; fi
    echo "write-denied:$w1 write-allowed:$w2 network:$net read-denied:$rd"
}

while IFS= read -r line; do
    report
done
