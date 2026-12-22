set shell := ["bash", "-euo", "pipefail", "-c"]

# Recipes are the contract: `setup` prepares, `test` proves. Everything else is a
# convenience for humans and CI.

default:
    @just --list

# Install dependencies. The only recipe allowed to touch the network.
setup:
    cargo fetch
    pnpm --prefix apps/desktop install --frozen-lockfile

# Run the whole suite and write the machine-readable verdict.
# The JUnit report is the verdict every gate reads, so it has to exist after a red run
# too: a recipe that copies the report only after a green run leaves a red suite with no
# evidence to read.
test:
    #!/usr/bin/env bash
    set -uo pipefail
    mkdir -p .hulahoop target/nextest/ci
    suite=0
    cargo nextest run --workspace --profile ci || suite=$?
    docs=0
    cargo test --workspace --doc || docs=$?
    cp -f target/nextest/ci/junit.xml .hulahoop/junit.xml
    exit $(( suite != 0 ? suite : docs ))

# Check formatting without changing files.
fmt-check: fmt-check-rust types-ui

# The Rust half of `fmt-check`.
fmt-check-rust:
    cargo fmt --all --check

# The desktop app's types.
types-ui:
    pnpm --prefix apps/desktop exec tsc --noEmit

# Format the workspace.
fmt:
    cargo fmt --all

# Compile the Tauri shell. CI runs this on Linux so a shell bug fails fast.
shell-check:
    bash scripts/shell-check.sh

# Lint with warnings as errors, then the two rules clippy cannot check:
# file length and inline tests (crates/source-check).
lint:
    cargo run -q -p hulahoop-source-check
    cargo clippy --workspace --all-targets -- -D warnings

# The desktop sends GraphQL as strings, so nothing compiles them: this posts every
# document to a throwaway server and fails on a field the schema dropped.
check-ui:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build -q --bin hulahoop
    data="$(mktemp -d)"
    ./target/debug/hulahoop serve --data-dir "$data" --port 9123 >"$data/server.log" 2>&1 &
    server=$!
    trap 'kill "$server" 2>/dev/null || true' EXIT
    for _ in $(seq 1 60); do [ -f "$data/connection.json" ] && break; sleep 0.5; done
    HULAHOOP_SERVER=http://127.0.0.1:9123 \
      HULAHOOP_TOKEN="$(jq -r .token "$data/connection.json")" \
      node scripts/check-ui-queries.mjs

# Run the desktop app's component tests.
test-ui:
    pnpm --prefix apps/desktop test

# Lint the desktop app: stylelint for the CSS, ESLint for the code. An error
# fails; a warning is a rule still being brought in.
lint-ui:
    pnpm --prefix apps/desktop exec stylelint "src/**/*.css"
    pnpm --prefix apps/desktop exec eslint src

# `ci-rust` and `ci-desktop` need nothing from each other, so CI on Linux runs
# them as two jobs side by side. A check added to either is in `ci` as well.
# What CI runs.
ci: ci-rust ci-desktop

# The Rust half of `ci`, with the check of the app's requests against a server.
ci-rust: fmt-check-rust entity-check lint test check-ui

# Rewrite crates/entity/src from a database built by the migrations. Run it
# after adding a migration; nothing else writes that folder. The new sources
# are written aside and swapped in afterwards: without src/ the entity crate
# has no target and cargo refuses to load the workspace.
entity:
    #!/usr/bin/env bash
    set -euo pipefail
    out="$(mktemp -d)"
    trap 'rm -rf "$out"' EXIT
    cargo run -q -p hulahoop-entity-gen -- "$out/src" >/dev/null
    rm -rf crates/entity/src
    mv "$out/src" crates/entity/src

# Fail when crates/entity/src is not what `just entity` writes.
entity-check:
    #!/usr/bin/env bash
    set -euo pipefail
    out="$(mktemp -d)"
    trap 'rm -rf "$out"' EXIT
    cargo run -q -p hulahoop-entity-gen -- "$out/src" >/dev/null
    if ! diff -r "$out/src" crates/entity/src; then
      echo "crates/entity/src differs from what the generator writes: run \`just entity\`" >&2
      exit 1
    fi

# The desktop app's half of `ci`. Nothing here compiles Rust.
ci-desktop: types-ui lint-ui test-ui
    pnpm --prefix apps/desktop build

# Start the server and the runner against a scratch data directory.
dev host="127.0.0.1" port="9000":
    ./scripts/dev.sh {{host}} {{port}}

# Attach a repository and create the three agents.
seed path:
    cargo run -q -p hulahoop-cli -- seed --repo {{path}}

# Build the macOS bundle for a Rust target triple, signed ad hoc.
bundle target:
    ./scripts/bundle.sh {{target}}

# Why can't the app reach the server? Steps through address, port, /health, token.
debug target="127.0.0.1:9000" port="":
    ./scripts/debug.sh {{target}} {{port}}

# Pack the hulahoop binary. No argument means this host.
headless target="":
    ./scripts/headless.sh {{target}}

# Redraw the app icon (PNG, icns, ico) from scripts/make-icons.py.
icons:
    python3 scripts/make-icons.py
