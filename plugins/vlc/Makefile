CC ?= gcc
PKG_CONFIG ?= pkg-config

AURA_C_DIR := ../macos-mediaext/aura-c
AURA_C_LIB := $(AURA_C_DIR)/target/release/libaura_c.a
BUILD_DIR  := build
PLUGIN     := $(BUILD_DIR)/libaura_plugin.so

VLC_CFLAGS := $(shell $(PKG_CONFIG) --cflags vlc-plugin)
VLC_LIBS   := $(shell $(PKG_CONFIG) --libs vlc-plugin)

CFLAGS  ?= -O2 -Wall -Wextra -Werror
LDFLAGS ?=

.PHONY: all clean rust-lib install

all: $(PLUGIN)

rust-lib:
	cargo build --release --manifest-path $(AURA_C_DIR)/Cargo.toml

$(PLUGIN): aura_vlc.c $(AURA_C_LIB)
	mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -fPIC -shared \
		-D__PLUGIN__ -DMODULE_STRING=\"aura\" \
		-I$(AURA_C_DIR)/include $(VLC_CFLAGS) \
		aura_vlc.c $(AURA_C_LIB) \
		-Wl,--exclude-libs,ALL \
		$(LDFLAGS) $(VLC_LIBS) -lpthread -ldl -lm \
		-o $(PLUGIN)
	@command -v strip >/dev/null 2>&1 && strip --strip-unneeded $(PLUGIN) || true

install: $(PLUGIN)
	./install-vlc-plugin.sh $(PLUGIN)

clean:
	rm -rf $(BUILD_DIR)
