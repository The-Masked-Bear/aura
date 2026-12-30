CC ?= gcc
STRIP ?= strip
PKG_CONFIG ?= pkg-config

AURA_C_DIR := ../macos-mediaext/aura-c
AURA_C_HDR := $(AURA_C_DIR)/include/aura_c.h
AURA_C_LIB := $(AURA_C_DIR)/target/release/libaura_c.a
BUILD_DIR  := build
PLUGIN     := $(BUILD_DIR)/libaura_plugin.so

VLC_CFLAGS := $(shell $(PKG_CONFIG) --cflags vlc-plugin)
VLC_LIBS   := $(shell $(PKG_CONFIG) --libs vlc-plugin)
UNAME_S    := $(shell uname -s)

ifeq ($(UNAME_S),Linux)
EXCLUDE_LIBS := -Wl,--exclude-libs,ALL
else
EXCLUDE_LIBS :=
endif

CFLAGS  ?= -O2 -Wall -Wextra -Werror
LDFLAGS ?=

.PHONY: all clean rust-lib install

all: $(PLUGIN)

rust-lib:
	cargo build --release --manifest-path $(AURA_C_DIR)/Cargo.toml

$(PLUGIN): aura_vlc.c $(AURA_C_HDR) $(AURA_C_LIB)
	@command -v $(PKG_CONFIG) >/dev/null 2>&1 && $(PKG_CONFIG) --exists vlc-plugin || (echo "vlc-plugin pkg-config package not found" >&2; exit 1)
	mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -fPIC -shared \
		-D__PLUGIN__ -DMODULE_STRING=\"aura\" \
		-I$(AURA_C_DIR)/include $(VLC_CFLAGS) \
		aura_vlc.c $(AURA_C_LIB) \
		$(EXCLUDE_LIBS) \
		$(LDFLAGS) $(VLC_LIBS) -lpthread -ldl -lm \
		-o $(PLUGIN)
	@command -v $(STRIP) >/dev/null 2>&1 && $(STRIP) --strip-unneeded $(PLUGIN) || true

install: $(PLUGIN)
	./install-vlc-plugin.sh $(PLUGIN)

clean:
	rm -rf $(BUILD_DIR)
