CC ?= gcc
PKG_CONFIG ?= pkg-config

AURA_C_DIR := ../macos-mediaext/aura-c
AURA_C_LIB := $(AURA_C_DIR)/target/release/libaura_c.a
BUILD_DIR  := build
SMOKE      := $(BUILD_DIR)/aura_ffmpeg_smoke

FF_CFLAGS := $(shell $(PKG_CONFIG) --cflags libavformat libavcodec libavutil)
FF_LIBS   := $(shell $(PKG_CONFIG) --libs libavformat libavcodec libavutil)

CFLAGS ?= -O2 -Wall -Wextra -Werror

.PHONY: all clean rust-lib test

all: $(SMOKE)

rust-lib:
	cargo build --release --manifest-path $(AURA_C_DIR)/Cargo.toml

$(BUILD_DIR)/auradec.o: auradec.c $(AURA_C_LIB)
	mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -I$(AURA_C_DIR)/include $(FF_CFLAGS) -c auradec.c -o $(BUILD_DIR)/auradec.o

$(SMOKE): aura_ffmpeg_smoke.c $(BUILD_DIR)/auradec.o $(AURA_C_LIB)
	mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) $(FF_CFLAGS) aura_ffmpeg_smoke.c $(BUILD_DIR)/auradec.o $(AURA_C_LIB) \
		$(FF_LIBS) -lpthread -ldl -lm -o $(SMOKE)

test: $(SMOKE)
	$(SMOKE) ../../docs/orbital_horizon_fec.aura

clean:
	rm -rf $(BUILD_DIR)
