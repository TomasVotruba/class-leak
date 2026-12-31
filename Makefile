.PHONY: build test

# build the binary; bin/class-leak is the committed launcher for it
build:
	cd rust && cargo build --release --locked && cp target/release/class-leak ../bin/.class-leak.bin

test:
	cd rust && cargo test --locked
