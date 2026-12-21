SHELL := cmd.exe
.SHELLFLAGS := /d /c
.DEFAULT_GOAL := help

.PHONY: help run run-debug build check portable

help:
	@echo make run         - Start the release editor
	@echo make run-debug   - Start the debug editor
	@echo make build       - Build the release editor
	@echo make check       - Run project checks
	@echo make portable    - Build and test the Windows x64 ZIP (GUI and CLI)
	@echo Optional video: make run VIDEO="C:\Videos\example clip.mp4"

run:
	cargo run --locked --release --bin studio $(if $(VIDEO),-- "$(VIDEO)")

run-debug:
	cargo run --locked --bin studio $(if $(VIDEO),-- "$(VIDEO)")

build:
	cargo build --locked --release --bin studio

portable:
	python -B scripts/build_portable.py

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test
	cargo build
