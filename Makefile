SHELL := cmd.exe
.SHELLFLAGS := /d /c
.DEFAULT_GOAL := help

.PHONY: help run run-debug build check portable check-media portable-check check-sandbox

help:
	@echo make check-sandbox ZIP=archive.zip REPORTS=tasks/qa/sandbox - Test a trusted ZIP offline
	@echo make run         - Start the release editor
	@echo make run-debug   - Start the debug editor
	@echo make build       - Build the release editor
	@echo make check       - Run project checks
	@echo make check-media - Run all media tests or select GROUP=freeze, visuals, project, export, edit, insert or player
	@echo make portable-check - Build and verify a preview ZIP
	@echo make portable    - Build and test the Windows x64 ZIP (GUI and CLI)
	@echo Optional video: make run VIDEO="C:\Videos\example clip.mp4"

run:
	cargo run --locked --release --bin studio $(if $(VIDEO),-- "$(VIDEO)")

run-debug:
	cargo run --locked --bin studio $(if $(VIDEO),-- "$(VIDEO)")

build:
	cargo build --locked --release --bin studio

check-media:
	python -B scripts/check_media.py$(if $(filter command,$(origin GROUP)), --group "$(GROUP)")

check-sandbox:
	$(if $(strip $(ZIP)),,$(error Set ZIP to a trusted archive))
	$(if $(strip $(REPORTS)),,$(error Set REPORTS to a task directory))
	python -B scripts/check_sandbox.py "$(ZIP)" --reports "$(REPORTS)" $(if $(filter 1,$(DISABLE_VGPU)),--disable-vgpu)

portable-check:
	python -B scripts/build_portable.py --preview

portable:
	python -B scripts/build_portable.py

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test
	cargo build
