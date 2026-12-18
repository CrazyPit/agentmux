# Every check this project has. CI runs the same recipes, so a green `just check` is a green CI.

set shell := ["bash", "-euo", "pipefail", "-c"]

# rustup's cargo must come first: a cargo from Homebrew ignores rust-toolchain.toml.
export PATH := env("HOME") + "/.cargo/bin:" + env("PATH")

# What test code may do and production code may not.
test_allowances := "-A clippy::unwrap_used -A clippy::expect_used -A clippy::panic -A clippy::indexing_slicing \
  -A clippy::arithmetic_side_effects -A clippy::unwrap_in_result -A clippy::missing_panics_doc \
  -A clippy::panic_in_result_fn -A clippy::string_slice -A clippy::get_unwrap -A clippy::too_many_lines \
  -A clippy::use_debug -A clippy::print_stderr -A clippy::print_stdout"

# List the recipes.
default:
    @just --list --unsorted

# Everything a change must pass.
check: fmt-check lint typos machete deny docs test

# Once per machine: the tools at the versions CI uses, and the git hooks.
setup:
    cargo install --locked cargo-nextest@0.9.152
    cargo install --locked cargo-deny@0.22.2
    cargo install --locked cargo-machete@0.10.1
    cargo install --locked cargo-llvm-cov@0.9.2
    cargo install --locked cargo-mutants@27.1.0
    cargo install --locked typos-cli@1.53.0
    cargo install --locked taplo-cli@0.10.0
    git config core.hooksPath .githooks
    @command -v gitleaks >/dev/null || echo "install gitleaks 8.30.1 too: the pre-commit hook needs it"

# Format all code.
fmt:
    cargo fmt --all
    taplo fmt

# Fail if something is not formatted.
fmt-check:
    cargo fmt --all --check
    taplo fmt --check

# Clippy: production code with every rule, then tests with the test allowances.
lint:
    cargo clippy --lib --locked
    cargo clippy --all-targets --locked -- {{ test_allowances }}

# Secrets in the working tree.
secrets:
    gitleaks dir --redact --no-banner .

# Spelling.
typos:
    typos

# Unused dependencies.
machete:
    cargo machete

# Vulnerable, abandoned, unlicensed or unexpected dependencies.
deny:
    cargo deny --locked check --hide-inclusion-graph

# Documentation builds and its links work.
docs:
    cargo doc --no-deps --locked --document-private-items

# All tests; `just test cancel` runs those with "cancel" in the name.
test *filter:
    cargo nextest run --locked {{ filter }}
    cargo test --doc --locked

# Line coverage; fails under the floor.
coverage:
    cargo llvm-cov nextest --locked --fail-under-lines 85

# Breaks the code in small ways and checks that a test notices. Slow.
mutants:
    CARGO_BUILD_WARNINGS=warn cargo mutants --test-tool nextest

# Asks a real, signed-in agent one short question. It spends a little of your plan.
live agent="claude" model="":
    cargo run --quiet --locked --example ask -- {{ agent }} {{ model }}

# Fix what can be fixed without thinking.
fix:
    cargo clippy --all-targets --fix --allow-dirty -- {{ test_allowances }}
    just fmt
