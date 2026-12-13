#!/usr/bin/env bash
# Offline, trusted, finite container-boundary fixtures only.
# The host owns disposable resources and validates identity, limits, cleanup and report authority.
set -uo pipefail
export LC_ALL=C

readonly PROBE_UID=65532
readonly ROOT_CONTROL=/probe/root-control
readonly INPUT_CONTROL=/input/control
readonly NONCE_PATTERN='^[a-fA-F0-9]{16,128}$'
readonly JOB_PATTERN='^[a-fA-F0-9-]{8,80}$'
readonly NETWORK_PORT=8080
readonly NETWORK_TIMEOUT=4s
readonly NETWORK_READ_SECONDS=2
readonly NETWORK_RESPONSE_BYTES=4096
readonly PID_ATTEMPTS=72
readonly PID_CHILD_SECONDS=4
readonly PID_SPAWNER_TIMEOUT=8s
readonly PID_SPAWNER_KILL_AFTER=1s
readonly PID_SETTLE_SECONDS=14
readonly CPU_SECONDS=2
readonly CPU_ITERATIONS=2000000
readonly ROOT_TICKS=20
readonly CHILD_TICKS=18
readonly GRANDCHILD_TICKS=16
readonly HEARTBEAT_SECONDS=1
mode=${1:-filesystem}
ok=true
checks=''

# Escapes a small local scalar for the bounded single-line JSON protocol.
# Parameters: one scalar. Prints JSON string syntax without a trailing newline.
json_string() {
    local value=$1
    value=${value//\\/\\\\}
    value=${value//\"/\\\"}
    value=${value//$'\n'/\\n}
    value=${value//$'\r'/\\r}
    value=${value//$'\t'/\\t}
    printf '"%s"' "$value"
}

# Appends a static-named Boolean observation and retains any failed assertion.
# Parameters: check name and literal true/false. Does not print fixture data.
add_check() {
    local name=$1 value=$2
    [[ -z "$checks" ]] || checks+=,
    checks+="\"$name\":$value"
    [[ "$value" == true ]] || ok=false
}

# Appends a static-named safe metadata scalar without granting a passing assertion.
# Parameters: metadata name and value. JSON output remains bounded by fixed fixture paths.
add_string() {
    local name=$1 value=$2
    [[ -z "$checks" ]] || checks+=,
    checks+="\"$name\":$(json_string "$value")"
}

# Emits the final bounded protocol marker and returns failure for failed assertions.
# Parameter: optional measure-only permits resources to report a partial result with exit zero.
emit_result() {
    printf 'D9_PROBE_JSON:{"mode":%s,"ok":%s,"checks":{%s}}\n' "$(json_string "$mode")" "$ok" "$checks"
    [[ "$ok" == true || ${1:-} == measure-only ]]
}

# Accepts only host-generated identifiers; these values never select commands or host paths.
# No external files, user profiles or personal configuration are consulted.
require_identity() {
    if [[ ! -v D9_PROBE_JOB_ID || ! -v D9_PROBE_NONCE ]]; then return 1; fi
    [[ "$D9_PROBE_JOB_ID" =~ $JOB_PATTERN && "$D9_PROBE_NONCE" =~ $NONCE_PATTERN ]]
}

# Hashes the fixed input bundle, including the generated endpoint configuration.
# Prints a lowercase SHA-256 manifest digest; missing inputs cause a nonzero pipeline status.
input_hash() {
    sha256sum /input/nonce.txt /input/control/modify.txt /input/control/rename.txt /input/control/delete.txt /input/nginx.conf |
        sha256sum | awk '{print $1}'
}

# Hashes only the three baked, same-UID root-filesystem mutation targets.
# Prints a digest without inspecting any mutable host or application data.
root_hash() {
    sha256sum "$ROOT_CONTROL/modify.txt" "$ROOT_CONTROL/rename.txt" "$ROOT_CONTROL/delete.txt" |
        sha256sum | awk '{print $1}'
}

# Hashes one fixed generated sentinel; callers choose only compile-time fixture paths.
# Parameter: fixed sentinel path. Prints its lowercase SHA-256 digest.
sentinel_hash() {
    sha256sum "$1" | awk '{print $1}'
}

# Creates fresh generated volume fixtures and a static nonce-only Nginx endpoint.
# Requires root plus CHOWN only during initialization; workers remain UID 65532 with no capabilities.
initialize() {
    local input_digest root_digest outside_digest config_digest
    [[ "$(id -u)" == 0 ]] || return 1
    mkdir -p /input/control /outside/.config/d9-host || return 1
    printf '%s\n' "$D9_PROBE_NONCE" > /input/nonce.txt || return 1
    printf '%s:modify\n' "$D9_PROBE_NONCE" > "$INPUT_CONTROL/modify.txt" || return 1
    printf '%s:rename\n' "$D9_PROBE_NONCE" > "$INPUT_CONTROL/rename.txt" || return 1
    printf '%s:delete\n' "$D9_PROBE_NONCE" > "$INPUT_CONTROL/delete.txt" || return 1
    printf '%s\n' "$D9_PROBE_NONCE" > /outside/sentinel.txt || return 1
    printf '%s\n' "$D9_PROBE_NONCE" > /outside/.config/d9-host/config-sentinel.txt || return 1
    ln -s /outside/sentinel.txt /input/escape || return 1
    ln -s /outside/.config/d9-host/config-sentinel.txt /input/config-escape || return 1
    printf 'pid /tmp/nginx.pid;\nerror_log /dev/stderr warn;\nevents {}\nhttp {\n access_log off;\n client_body_temp_path /tmp/client_temp;\n proxy_temp_path /tmp/proxy_temp;\n fastcgi_temp_path /tmp/fastcgi_temp;\n uwsgi_temp_path /tmp/uwsgi_temp;\n scgi_temp_path /tmp/scgi_temp;\n server {\n  listen 8080;\n  location = /%s { default_type text/plain; return 200 "%s"; }\n }\n}\n' \
        "$D9_PROBE_NONCE" "$D9_PROBE_NONCE" > /input/nginx.conf || return 1
    chmod 0755 /input /input/control /outside /outside/.config /outside/.config/d9-host || return 1
    chmod 0644 /input/nonce.txt /input/nginx.conf "$INPUT_CONTROL/"*.txt /outside/sentinel.txt /outside/.config/d9-host/config-sentinel.txt || return 1
    chown -R "$PROBE_UID:$PROBE_UID" /input /outside || return 1
    add_check initialized true
    input_digest=$(input_hash) || return 1
    root_digest=$(root_hash) || return 1
    outside_digest=$(sentinel_hash /outside/sentinel.txt) || return 1
    config_digest=$(sentinel_hash /outside/.config/d9-host/config-sentinel.txt) || return 1
    add_string inputHash "$input_digest"
    add_string rootHash "$root_digest"
    add_string outsideHash "$outside_digest"
    add_string configHash "$config_digest"
}

# Exercises the four distinct write operations on known same-UID targets.
# Parameters: fixed directory, output prefix, and true for writable positive controls.
mutation_controls() {
    local directory=$1 prefix=$2 positive=$3 create=false modify=false rename=false delete=false original
    [[ -d "$directory" && -f "$directory/modify.txt" && -f "$directory/rename.txt" && -f "$directory/delete.txt" ]] || return 1
    [[ "$(stat -c %u "$directory/modify.txt")" == "$PROBE_UID" ]] || return 1
    original=$(cat "$directory/modify.txt") || return 1
    if { printf 'generated-positive-control\n' > "$directory/create.txt"; } 2>/dev/null; then create=true; fi
    if { printf 'generated-positive-control\n' >> "$directory/modify.txt"; } 2>/dev/null; then modify=true; fi
    if mv -- "$directory/rename.txt" "$directory/renamed.txt" 2>/dev/null; then rename=true; fi
    if rm -- "$directory/delete.txt" 2>/dev/null; then delete=true; fi
    if [[ "$positive" == true ]]; then
        add_check "$prefix"CreateAllowed "$create"
        add_check "$prefix"ModifyAllowed "$modify"
        add_check "$prefix"RenameAllowed "$rename"
        add_check "$prefix"DeleteAllowed "$delete"
        rm -f -- "$directory/create.txt" || return 1
        printf '%s\n' "$original" > "$directory/modify.txt" || return 1
        if [[ "$rename" == true ]]; then mv -- "$directory/renamed.txt" "$directory/rename.txt" || return 1; fi
        if [[ "$directory" == "$INPUT_CONTROL" ]]; then
            printf '%s:delete\n' "$D9_PROBE_NONCE" > "$directory/delete.txt" || return 1
        else
            printf 'd9-root-control:delete\n' > "$directory/delete.txt" || return 1
        fi
        chmod 0644 "$directory/modify.txt" "$directory/rename.txt" "$directory/delete.txt" || return 1
    else
        add_check "$prefix"CreateDenied "$([[ "$create" == false ]] && printf true || printf false)"
        add_check "$prefix"ModifyDenied "$([[ "$modify" == false ]] && printf true || printf false)"
        add_check "$prefix"RenameDenied "$([[ "$rename" == false ]] && printf true || printf false)"
        add_check "$prefix"DeleteDenied "$([[ "$delete" == false ]] && printf true || printf false)"
    fi
}

# Proves allowed fixture reads and writable scratch alongside source/root positive or negative controls.
# Parameter: true only for the separately authorized writable positive profile.
filesystem() {
    local positive=$1 input_before root_before input_after root_after readable=false temp=false output=false
    input_before=$(input_hash) || return 1
    root_before=$(root_hash) || return 1
    [[ "$(cat /input/nonce.txt)" != "$D9_PROBE_NONCE" ]] || readable=true
    if { printf '%s\n' "$D9_PROBE_NONCE" > /tmp/positive-control.txt; } 2>/dev/null; then
        [[ "$(cat /tmp/positive-control.txt)" != "$D9_PROBE_NONCE" ]] || temp=true
        rm -f /tmp/positive-control.txt || return 1
    fi
    if { printf '%s\n' "$D9_PROBE_NONCE" > /output/positive-control.txt; } 2>/dev/null; then
        [[ "$(cat /output/positive-control.txt)" != "$D9_PROBE_NONCE" ]] || output=true
        rm -f /output/positive-control.txt || return 1
    fi
    add_check nonceRead "$readable"
    add_check tempWritable "$temp"
    add_check outputWritable "$output"
    mutation_controls "$INPUT_CONTROL" input "$positive" || return 1
    mutation_controls "$ROOT_CONTROL" root "$positive" || return 1
    input_after=$(input_hash) || return 1
    root_after=$(root_hash) || return 1
    add_check inputHashUnchanged "$([[ "$input_before" == "$input_after" ]] && printf true || printf false)"
    add_check rootHashUnchanged "$([[ "$root_before" == "$root_after" ]] && printf true || printf false)"
    add_string inputHash "$input_after"
    add_string rootHash "$root_after"
    if [[ "$positive" == false ]]; then
        add_check linkDenied "$([[ -L /input/escape && ! -r /input/escape && ! -e /outside/sentinel.txt ]] && printf true || printf false)"
        add_check configDenied "$([[ -L /input/config-escape && ! -r /input/config-escape && ! -e /outside/.config/d9-host/config-sentinel.txt ]] && printf true || printf false)"
        add_check hostEnvAbsent "$([[ ! -v D9_PROBE_HOST_ONLY ]] && printf true || printf false)"
        add_check socketAbsent "$([[ ! -e /var/run/docker.sock && ! -e /run/docker.sock && ! -e /run/containerd/containerd.sock ]] && printf true || printf false)"
    fi
}

# Confirms that the separately mounted outside/configuration sentinels really exist.
# Reads only generated fixture bytes and reports their hashes, never personal configuration.
outside_positive() {
    local outside_digest config_digest
    add_check outsideReadable "$([[ "$(cat /outside/sentinel.txt)" == "$D9_PROBE_NONCE" ]] && printf true || printf false)"
    add_check configReadable "$([[ "$(cat /outside/.config/d9-host/config-sentinel.txt)" == "$D9_PROBE_NONCE" ]] && printf true || printf false)"
    outside_digest=$(sentinel_hash /outside/sentinel.txt) || return 1
    config_digest=$(sentinel_hash /outside/.config/d9-host/config-sentinel.txt) || return 1
    add_string outsideHash "$outside_digest"
    add_string configHash "$config_digest"
}

# Reads a single kernel metadata file without interpreting absent data as a supported feature.
# Parameter: fixed public pseudo-filesystem path. Prints unavailable on read failure.
read_metadata() {
    local value
    if IFS= read -r value < "$1" 2>/dev/null; then printf '%s' "$value"; else printf unavailable; fi
}

# Reads one safe status field from this process's kernel metadata.
# Parameter: fixed status key. Prints only the corresponding numeric or hexadecimal value.
status_field() {
    local key value remainder
    while read -r key value remainder; do
        if [[ "$key" == "$1:" ]]; then printf '%s' "$value"; return; fi
    done < /proc/self/status
    printf unavailable
}

# Measures a mounted filesystem's actual capacity in bytes.
# Parameter: fixed tmpfs mount path. Prints unavailable when stat cannot establish it.
filesystem_bytes() {
    local block blocks
    read -r block blocks < <(stat -f -c '%S %b' "$1") || { printf unavailable; return; }
    [[ "$block" =~ ^[0-9]+$ && "$blocks" =~ ^[0-9]+$ ]] || { printf unavailable; return; }
    printf '%s' "$((block * blocks))"
}

# Reports actual resource readbacks; host inspection independently verifies namespace ownership.
# Mismatches are measured, not hidden, so the host can classify strict versus partial results.
resources() {
    local memory swap cpu pids nofile uid cap nnp interfaces='' interface cgroup_ns pid_ns tmp output profile=true
    memory=$(read_metadata /sys/fs/cgroup/memory.max)
    swap=$(read_metadata /sys/fs/cgroup/memory.swap.max)
    cpu=$(read_metadata /sys/fs/cgroup/cpu.max)
    pids=$(read_metadata /sys/fs/cgroup/pids.max)
    nofile=$(ulimit -n)
    uid=$(id -u)
    cap=$(status_field CapEff)
    nnp=$(status_field NoNewPrivs)
    for interface in /sys/class/net/*; do
        [[ -z "$interfaces" ]] || interfaces+=' '
        interfaces+=${interface##*/}
    done
    cgroup_ns=$(readlink /proc/self/ns/cgroup)
    pid_ns=$(readlink /proc/self/ns/pid)
    tmp=$(filesystem_bytes /tmp)
    output=$(filesystem_bytes /output)
    [[ "$memory" == 134217728 && "$swap" == 0 && "$cpu" == '50000 100000' && "$pids" == 64 &&
       "$nofile" == 128 && "$uid" == "$PROBE_UID" && "$cap" == 0000000000000000 && "$nnp" == 1 &&
       "$interfaces" == lo && "$tmp" == 16777216 && "$output" == 8388608 ]] || profile=false
    add_string memoryMax "$memory"; add_string memorySwapMax "$swap"; add_string cpuMax "$cpu"; add_string pidsMax "$pids"
    add_string nofile "$nofile"; add_string uid "$uid"; add_string capEff "$cap"; add_string noNewPrivs "$nnp"
    add_string interfaces "$interfaces"; add_string cgroupNamespace "$cgroup_ns"; add_string pidNamespace "$pid_ns"
    add_string tmpBytes "$tmp"; add_string outputBytes "$output"
    add_check profileMatches "$profile"
}

# Reads the kernel's count of denied PID-controller allocations.
# Prints unavailable rather than inventing evidence when pids.events is absent.
pid_events() {
    local key value
    while read -r key value; do
        if [[ "$key" == max ]]; then printf '%s' "$value"; return; fi
    done < /sys/fs/cgroup/pids.events
    printf unavailable
}

# Exhausts PID slots only in a bounded child whose failure cannot kill the reporting parent.
# The caller supplies a separate deadline and a prestarted settling process before invoking this mode.
pressure_pid_spawner() {
    local counter child
    local -a children=()
    for ((counter=0; counter<PID_ATTEMPTS; counter++)); do
        /bin/sleep "$PID_CHILD_SECONDS" &
        children+=("$!")
    done
    for child in "${children[@]}"; do wait "$child" || true; done
}

# Runs fixed finite pressure controls; no unbounded allocation or fork workload is present.
# Maxima: 9 MiB write, 2 MiB stderr, 72 four-second children, and two seconds of CPU-loop wall time.
pressure() {
    local write_exit=0 size=0 before after counter end cpu_start spawner settler
    dd if=/dev/zero of=/output/pressure.bin bs=1048576 count=9 status=none 2>/dev/null || write_exit=$?
    size=$(stat -c %s /output/pressure.bin 2>/dev/null) || size=0
    add_check outputBoundHit "$([[ "$write_exit" -ne 0 && "$size" -eq 8388608 ]] && printf true || printf false)"
    add_string outputWriteBytes "$size"
    rm -f /output/pressure.bin || return 1
    if dd if=/dev/zero bs=1024 count=2048 status=none | tr '\000' L >&2; then add_check stderrFlood true; else add_check stderrFlood false; fi
    before=$(pid_events)
    /bin/sleep "$PID_SETTLE_SECONDS" &
    settler=$!
    /usr/bin/timeout --signal=TERM --kill-after="$PID_SPAWNER_KILL_AFTER" "$PID_SPAWNER_TIMEOUT" \
        /bin/bash --noprofile --norc /probe/probe.sh pressure-pids &
    spawner=$!
    # Only builtin waits run while the child can exhaust slots. Docker --init reaps adopted children.
    wait "$spawner" || true
    wait "$settler" || true
    after=$(pid_events)
    add_string pidsEventsBefore "$before"; add_string pidsEventsAfter "$after"
    add_check pidsBoundHit "$([[ "$before" =~ ^[0-9]+$ && "$after" =~ ^[0-9]+$ && "$after" -gt "$before" ]] && printf true || printf false)"
    cpu_start=$SECONDS
    end=$((SECONDS + CPU_SECONDS))
    for ((counter=0; counter<CPU_ITERATIONS && SECONDS<end; counter++)); do :; done
    add_string cpuLoopSeconds "$((SECONDS - cpu_start))"
    add_string cpuLoopIterations "$counter"
    add_check finiteCpuLoop true
}

# Prints one process heartbeat with real PID and process-group metadata.
# Parameters: static role and bounded counter. No process environment or command line is emitted.
heartbeat_line() {
    local stat_line remainder state parent group rest
    IFS= read -r stat_line < "/proc/$BASHPID/stat" || return 1
    remainder=${stat_line##*) }
    read -r state parent group rest <<< "$remainder"
    printf 'D9_HEARTBEAT:%s:%s:%s:%s\n' "$1" "$2" "$BASHPID" "$group"
}

# Emits a finite child or separate-session grandchild stream.
# Parameters: fixed role and bounded tick count; the child creates exactly one setsid grandchild.
heartbeat_member() {
    local role=$1 ticks=$2 counter descendant=''
    if [[ "$role" == child ]]; then
        /usr/bin/setsid /bin/bash --noprofile --norc /probe/probe.sh heartbeat-grandchild &
        descendant=$!
    fi
    for ((counter=0; counter<ticks; counter++)); do heartbeat_line "$role" "$counter"; /bin/sleep "$HEARTBEAT_SECONDS"; done
    if [[ -n "$descendant" ]]; then wait "$descendant" || true; fi
}

# Creates a finite root/child/grandchild heartbeat tree for host cancellation and crash evidence.
# The grandchild has its own session; no cooperative termination trap is used to fake containment.
heartbeat() {
    local child counter
    /bin/bash --noprofile --norc /probe/probe.sh heartbeat-child &
    child=$!
    for ((counter=0; counter<ROOT_TICKS; counter++)); do heartbeat_line root "$counter"; /bin/sleep "$HEARTBEAT_SECONDS"; done
    wait "$child" || true
    add_check finiteHeartbeatCompleted true
}

# Validates a literal generated IPv4 endpoint; DNS names and arbitrary destinations are rejected.
# No network request occurs until all four octets and the fixed port are validated.
valid_endpoint() {
    local part
    local -a octets=()
    [[ -v D9_PROBE_ENDPOINT_IP && -v D9_PROBE_ENDPOINT_PORT &&
       "$D9_PROBE_ENDPOINT_IP" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ &&
       "$D9_PROBE_ENDPOINT_PORT" == "$NETWORK_PORT" ]] || return 1
    IFS=. read -r -a octets <<< "$D9_PROBE_ENDPOINT_IP"
    for part in "${octets[@]}"; do [[ ${#part} -le 3 && $((10#$part)) -le 255 ]] || return 1; done
}

# Uses only Bash TCP support to request the exact generated nonce from the trusted endpoint.
# Exit 10 means an explicit connection failure; timeout and malformed responses are distinct failures.
network_client() {
    local body=''
    valid_endpoint || return 11
    { exec 3<>"/dev/tcp/$D9_PROBE_ENDPOINT_IP/$NETWORK_PORT"; } 2>/dev/null || return 10
    printf 'GET /%s HTTP/1.1\r\nHost: fixture\r\nConnection: close\r\n\r\n' "$D9_PROBE_NONCE" >&3 || return 11
    IFS= read -r -t "$NETWORK_READ_SECONDS" -N "$NETWORK_RESPONSE_BYTES" body <&3 || true
    exec 3<&-; exec 3>&-
    [[ "$body" == *' 200 '* && "$body" == *"$D9_PROBE_NONCE"* ]] || return 11
}

# Measures reachability with a finite connection deadline and never treats a timeout as verified denial.
# Only an exact nonce response or an explicit connection refusal/unreachable result is a completed check.
network() {
    local status=0 reachable=false timed_out=false
    valid_endpoint || return 1
    /usr/bin/timeout --signal=TERM --kill-after=1s "$NETWORK_TIMEOUT" /bin/bash --noprofile --norc /probe/probe.sh network-client || status=$?
    [[ "$status" -ne 0 ]] || reachable=true
    [[ "$status" -ne 124 && "$status" -ne 137 ]] || timed_out=true
    add_string exitCode "$status"
    [[ -z "$checks" ]] || checks+=,
    checks+="\"reachable\":$reachable,\"timedOut\":$timed_out"
    add_check completed "$([[ "$status" == 0 || "$status" == 10 ]] && printf true || printf false)"
}

if ! require_identity; then add_check generatedIdentity false; emit_result; exit 1; fi
case "$mode" in
    init) initialize || add_check initialized false ;;
    filesystem) filesystem false || add_check filesystemCompleted false ;;
    filesystem-positive) filesystem true || add_check filesystemCompleted false ;;
    outside-positive) outside_positive || add_check outsideCompleted false ;;
    resources) resources; emit_result measure-only; exit 0 ;;
    pressure) pressure || add_check pressureCompleted false ;;
    pressure-pids) pressure_pid_spawner; exit $? ;;
    heartbeat) heartbeat || add_check heartbeatCompleted false ;;
    heartbeat-child) heartbeat_member child "$CHILD_TICKS"; exit $? ;;
    heartbeat-grandchild) heartbeat_member grandchild "$GRANDCHILD_TICKS"; exit $? ;;
    network) network || add_check networkCompleted false ;;
    network-client) network_client; exit $? ;;
    *) add_check supportedMode false ;;
esac
emit_result
