.PHONY: build test

# build the Rust port; bin/class-leak-rust is the committed launcher for it
build:
	cd rust && cargo build --release --locked && cp target/release/class-leak ../bin/.class-leak-rust.bin

test:
	cd rust && cargo test --locked
