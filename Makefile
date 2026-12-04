PYTHON ?= python3
CARGO ?= cargo
RUSTC ?= rustc
COVERAGE ?= 0
.DEFAULT_GOAL := build
CONTRACT_OUTPUT_DIR ?= /tmp/cadaver-rs-contract
COVERAGE_DIR ?= $(CONTRACT_OUTPUT_DIR)/coverage
RUST_TARGET_DIR ?= target/ci

RUST_READLINE_DIR = $(RUST_TARGET_DIR)/contract/readline
RUST_NO_READLINE_DIR = $(RUST_TARGET_DIR)/contract/no-readline
RUST_TEST_READLINE_DIR = $(RUST_TARGET_DIR)/test/rust/readline
RUST_TEST_NO_READLINE_DIR = $(RUST_TARGET_DIR)/test/rust/no-readline
RUST_COVERAGE_TEST_READLINE_DIR = $(RUST_TARGET_DIR)/coverage/unit/readline
RUST_COVERAGE_TEST_NO_READLINE_DIR = \
	$(RUST_TARGET_DIR)/coverage/unit/no-readline
RUST_COVERAGE_READLINE_DIR = $(RUST_TARGET_DIR)/coverage/contract/readline
RUST_COVERAGE_NO_READLINE_DIR = \
	$(RUST_TARGET_DIR)/coverage/contract/no-readline
RUST_COVERAGE_READLINE_RAW = $(COVERAGE_DIR)/contract/readline/raw
RUST_COVERAGE_NO_READLINE_RAW = $(COVERAGE_DIR)/contract/no-readline/raw
C_PROFILE_DIR = $(CONTRACT_OUTPUT_DIR)/c

RUST_SYSROOT = $(shell $(RUSTC) --print sysroot)
RUST_HOST = $(shell $(RUSTC) -vV | awk '/^host: / { print $$2 }')
LLVM_TOOLS_DIR = $(RUST_SYSROOT)/lib/rustlib/$(RUST_HOST)/bin
LLVM_PROFDATA ?= $(LLVM_TOOLS_DIR)/llvm-profdata
LLVM_COV ?= $(LLVM_TOOLS_DIR)/llvm-cov

.PHONY: build build-release test test-contract test-contract-c \
	test-contract-matrix test-full build-contract-rust \
	build-contract-rust-coverage build-contract-c

build:
	$(CARGO) build --locked

build-release:
	$(CARGO) build --release --locked

test:
ifeq ($(COVERAGE),1)
	@status=0; \
	mkdir -p "$(COVERAGE_DIR)/unit/readline" || status=$$?; \
	CARGO_TARGET_DIR="$(RUST_COVERAGE_TEST_READLINE_DIR)" \
		$(CARGO) llvm-cov test --all-targets --locked \
		--manifest-path Cargo.toml --text \
		--output-path "$(COVERAGE_DIR)/unit/readline/summary.txt" \
		|| status=$$?; \
	mkdir -p "$(COVERAGE_DIR)/unit/no-readline" || status=$$?; \
	CARGO_TARGET_DIR="$(RUST_COVERAGE_TEST_NO_READLINE_DIR)" \
		$(CARGO) llvm-cov test --all-targets --locked \
		--manifest-path Cargo.toml --no-default-features --text \
		--output-path "$(COVERAGE_DIR)/unit/no-readline/summary.txt" \
		|| status=$$?; \
	exit $$status
else
	@status=0; \
	$(CARGO) test --locked --manifest-path Cargo.toml \
		--target-dir "$(RUST_TEST_READLINE_DIR)" || status=$$?; \
	$(CARGO) test --locked --manifest-path Cargo.toml \
		--target-dir "$(RUST_TEST_NO_READLINE_DIR)" \
		--no-default-features || status=$$?; \
	exit $$status
endif

build-contract-rust:
	$(CARGO) build --locked --manifest-path Cargo.toml \
		--target-dir "$(RUST_READLINE_DIR)"
	$(CARGO) build --locked --manifest-path Cargo.toml \
		--target-dir "$(RUST_NO_READLINE_DIR)" --no-default-features

build-contract-rust-coverage:
	@status=0; \
	( \
		CARGO_TARGET_DIR="$(RUST_COVERAGE_READLINE_DIR)"; \
		export CARGO_TARGET_DIR; \
		eval "$$($(CARGO) llvm-cov show-env --sh)" && \
			$(CARGO) build --locked --manifest-path Cargo.toml \
				--target-dir "$(RUST_COVERAGE_READLINE_DIR)" \
	) || status=$$?; \
	( \
		CARGO_TARGET_DIR="$(RUST_COVERAGE_NO_READLINE_DIR)"; \
		export CARGO_TARGET_DIR; \
		eval "$$($(CARGO) llvm-cov show-env --sh)" && \
			$(CARGO) build --locked --manifest-path Cargo.toml \
				--target-dir "$(RUST_COVERAGE_NO_READLINE_DIR)" \
				--no-default-features \
	) || status=$$?; \
	exit $$status

build-contract-c:
	@if [ ! -d upstream/cadaver/neon/macros ]; then \
		git submodule update --init --recursive -- upstream/cadaver; \
	fi
	$(PYTHON) tests/contract/build_profiles.py \
		--output-dir "$(C_PROFILE_DIR)"

ifeq ($(COVERAGE),1)
test-contract: build-contract-rust-coverage
else
test-contract: build-contract-rust
endif
test-contract:
ifeq ($(COVERAGE),1)
	@status=0; \
	readline_status=0; \
	no_readline_status=0; \
	mkdir -p "$(CONTRACT_OUTPUT_DIR)/logs" \
		"$(RUST_COVERAGE_READLINE_RAW)" \
		"$(RUST_COVERAGE_NO_READLINE_RAW)" || status=$$?; \
	LLVM_PROFILE_FILE="$(RUST_COVERAGE_READLINE_RAW)/cadaver-rs-%p-%14m.profraw" \
		$(PYTHON) tests/contract/run.py --implementation rust \
		--binary "$(RUST_COVERAGE_READLINE_DIR)/debug/cadaver-rs" \
		--profile readline \
		> "$(CONTRACT_OUTPUT_DIR)/logs/rust-readline-coverage.log" 2>&1 \
		|| readline_status=$$?; \
	cat "$(CONTRACT_OUTPUT_DIR)/logs/rust-readline-coverage.log"; \
	printf 'rust/readline: exit=%s\n' "$$readline_status"; \
	if [ $$readline_status -ne 0 ] && [ $$status -eq 0 ]; then \
		status=$$readline_status; \
	fi; \
	raw_profile="$(RUST_COVERAGE_NO_READLINE_RAW)/cadaver-rs-%p-%14m.profraw"; \
	LLVM_PROFILE_FILE="$$raw_profile" \
		$(PYTHON) tests/contract/run.py --implementation rust \
		--binary "$(RUST_COVERAGE_NO_READLINE_DIR)/debug/cadaver-rs" \
		--profile no-readline \
		> "$(CONTRACT_OUTPUT_DIR)/logs/rust-no-readline-coverage.log" 2>&1 \
		|| no_readline_status=$$?; \
	cat "$(CONTRACT_OUTPUT_DIR)/logs/rust-no-readline-coverage.log"; \
	printf 'rust/no-readline: exit=%s\n' "$$no_readline_status"; \
	if [ $$no_readline_status -ne 0 ] && [ $$status -eq 0 ]; then \
		status=$$no_readline_status; \
	fi; \
	$(PYTHON) tests/contract/coverage.py merge \
		--profile-dir "$(RUST_COVERAGE_READLINE_RAW)" \
		--binary "$(RUST_COVERAGE_READLINE_DIR)/debug/cadaver-rs" \
		--llvm-profdata "$(LLVM_PROFDATA)" --llvm-cov "$(LLVM_COV)" \
		--output-dir "$(COVERAGE_DIR)/contract/readline/report" \
		|| status=$$?; \
	$(PYTHON) tests/contract/coverage.py merge \
		--profile-dir "$(RUST_COVERAGE_NO_READLINE_RAW)" \
		--binary "$(RUST_COVERAGE_NO_READLINE_DIR)/debug/cadaver-rs" \
		--llvm-profdata "$(LLVM_PROFDATA)" --llvm-cov "$(LLVM_COV)" \
		--output-dir "$(COVERAGE_DIR)/contract/no-readline/report" \
		|| status=$$?; \
	exit $$status
else
	$(PYTHON) tests/contract/run_matrix.py \
		--output-dir "$(CONTRACT_OUTPUT_DIR)" \
		--implementation rust \
		--rust-readline-binary \
		"$(RUST_READLINE_DIR)/debug/cadaver-rs" \
		--rust-no-readline-binary \
		"$(RUST_NO_READLINE_DIR)/debug/cadaver-rs"
endif

test-contract-c: build-contract-c
	$(PYTHON) tests/contract/run_matrix.py \
		--output-dir "$(CONTRACT_OUTPUT_DIR)" \
		--implementation c \
		--c-readline-binary "$(C_PROFILE_DIR)/readline/cadaver" \
		--c-no-readline-binary \
		"$(C_PROFILE_DIR)/no-readline/cadaver"

test-contract-matrix: build-contract-rust build-contract-c
	$(PYTHON) tests/contract/run_matrix.py \
		--output-dir "$(CONTRACT_OUTPUT_DIR)" \
		--c-readline-binary "$(C_PROFILE_DIR)/readline/cadaver" \
		--c-no-readline-binary \
		"$(C_PROFILE_DIR)/no-readline/cadaver" \
		--rust-readline-binary \
		"$(RUST_READLINE_DIR)/debug/cadaver-rs" \
		--rust-no-readline-binary \
		"$(RUST_NO_READLINE_DIR)/debug/cadaver-rs"

test-full:
	$(PYTHON) tests/contract/run_full.py \
		--coverage-dir "$(COVERAGE_DIR)" \
		--rust-target-dir "$(RUST_TARGET_DIR)" \
		--llvm-profdata "$(LLVM_PROFDATA)" \
		--llvm-cov "$(LLVM_COV)"
