TARGET = thumbv7em-none-eabihf

.PHONY: lint test doc

lint:
	cargo fmt --check
	cargo clippy --all-targets --all-features -- -D warnings -D missing_docs
	cargo clippy --target $(TARGET) -- -D warnings -D missing_docs
	cargo clippy --target $(TARGET) --all-features -- -D warnings -D missing_docs

test:
	cargo test --all-features

doc:
	RUSTDOCFLAGS="-D warnings" cargo doc --all-features --no-deps
