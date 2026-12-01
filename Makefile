# Layer development tasks. No CI: everything here is run locally.
#
#   make            build release binary
#   make check      fmt check, warnings-as-errors build, full tests
#   make test       debug tests
#   make test-rel   release tests
#   make serve      launch the Studio
#   make e2e        Playwright Studio acceptance (needs Playwright Python)
#   make fuzz       10,000 malformed-input cases
#   make bench      full benchmark run
#   make coverage   cargo-llvm-cov summary (if installed)
#   make clean

CARGO ?= cargo
PYTHON ?= python3

.PHONY: all build check test test-rel serve e2e fuzz bench coverage examples fmt clean help

all: build

build:
	$(CARGO) build --release

test:
	$(CARGO) test

test-rel:
	$(CARGO) test --release

check: fmt
	RUSTFLAGS="-D warnings" $(CARGO) build --release
	$(CARGO) test
	$(CARGO) test --release

fmt:
	$(CARGO) fmt --all -- --check

serve: build
	./target/release/layer

e2e: build
	$(PYTHON) e2e/studio_e2e.py

fuzz:
	$(CARGO) run --release -p layer-fuzz -- --count 10000

bench:
	$(CARGO) run --release -p layer-bench -- --full

coverage:
	$(CARGO) llvm-cov --workspace --summary-only

examples:
	$(CARGO) run --release -p layer-examples

clean:
	$(CARGO) clean

help:
	@sed -n '2,12p' Makefile
