# CI uses the same targets as local development. Minimum-version checks
# run on dedicated toolchains; `make check` uses the installed toolchains.
.DEFAULT_GOAL := help

STATICCHECK := go run honnef.co/go/tools/cmd/staticcheck@v0.8.2

.PHONY: help setup check check-all vectors-check
help:
	@echo "make check              vectors-check + go-check + rust-check"
	@echo "make check-all          check + go-fuzz + rust-proptest-deep (slower)"
	@echo "make setup              cache pinned Staticcheck and show Rust prerequisites"
	@echo "make vectors-check      check generated JSON without writing files"
	@echo "make go-check           go-vet + go-fmt + go-staticcheck + go-test"
	@echo "make rust-check         rust-fmt, Clippy and tests (default, rand, cli, all)"
	@echo "make rust-lib-check     check library only (default and rand) for MSRV CI"
	@echo "make rust-clippy[-rand|-cli|-all]  lint one feature configuration"
	@echo "make rust-test[-rand|-cli|-all]    test one feature configuration"
	@echo "make go-fuzz            extended Go fuzzing (30s, capped at 2m)"
	@echo "make rust-proptest-deep 100k proptest cases (capped at 5m)"

check: vectors-check go-check rust-check
check-all: check go-fuzz rust-proptest-deep

setup: go-tools
	@echo "Rust: ensure rustfmt and clippy are installed (rustup component add rustfmt clippy)."

vectors-check:
	python3 testvectors/generate.py --check

.PHONY: go-tools go-check go-vet go-fmt go-staticcheck go-test
go-tools:
	cd go && $(STATICCHECK) -version

go-check: go-vet go-fmt go-staticcheck go-test

go-vet:
	cd go && nice go vet ./...

go-fmt:
	@cd go && files=$$(nice gofmt -l .) && \
		if test -n "$$files"; then echo "Run gofmt on:"; echo "$$files"; exit 1; fi

go-staticcheck:
	cd go && nice $(STATICCHECK) ./...

go-test:
	cd go && nice go test ./... -timeout 60s

.PHONY: rust-check rust-lib-check rust-fmt
rust-check: rust-fmt rust-clippy rust-clippy-rand rust-clippy-cli rust-clippy-all \
            rust-test rust-test-rand rust-test-cli rust-test-all

rust-lib-check:
	cd rust && cargo check --locked --lib
	cd rust && cargo check --locked --lib --features rand

rust-fmt:
	cd rust && nice cargo fmt -- --check

rust-clippy rust-test: FEATURES :=
rust-clippy-rand rust-test-rand: FEATURES := --features rand
rust-clippy-cli rust-test-cli: FEATURES := --features cli
rust-clippy-all rust-test-all: FEATURES := --all-features

.PHONY: rust-clippy rust-clippy-rand rust-clippy-cli rust-clippy-all
rust-clippy rust-clippy-rand rust-clippy-cli rust-clippy-all:
	cd rust && nice cargo clippy --locked --all-targets $(FEATURES) -- -D warnings

.PHONY: rust-test rust-test-rand rust-test-cli rust-test-all
rust-test rust-test-rand rust-test-cli rust-test-all:
	cd rust && nice timeout 60 cargo test --locked $(FEATURES)

.PHONY: go-fuzz rust-proptest-deep
go-fuzz:
	cd go && nice go test -fuzz=FuzzCompute -fuzztime=30s -timeout=2m .

rust-proptest-deep:
	cd rust && PROPTEST_CASES=100000 nice timeout 300 cargo test --locked --test properties
