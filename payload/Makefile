#   Copyright (C) 2023 John Törnblom
#
# This file is free software; you can redistribute it and/or modify it
# under the terms of the GNU General Public License as published by
# the Free Software Foundation; either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful, but
# WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
# General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program; see the file COPYING. If not see
# <http://www.gnu.org/licenses/>.

PS5_HOST ?= ps5
PS5_PORT ?= 9021

ifdef PS5_PAYLOAD_SDK
    include $(PS5_PAYLOAD_SDK)/toolchain/prospero.mk
else
    $(error PS5_PAYLOAD_SDK is undefined)
endif

ELF := ps5-rich-presence.elf

CFLAGS := -Wall -Werror -g

all: $(ELF)

# BearSSL (third_party/bearssl, MIT), for the HTTPS upload of icons. Built once
# into a static library; the link only takes the parts upload.c uses.
BEARSSL     := third_party/bearssl
BEARSSL_SRC := $(sort $(wildcard $(BEARSSL)/src/*/*.c))
BEARSSL_OBJ := $(patsubst $(BEARSSL)/src/%.c,build/bearssl/%.o,$(BEARSSL_SRC))
BEARSSL_LIB := build/libbearssl.a

SRCS    := server.c disc.c eden.c upload.c trust_anchors.c
HEADERS := disc.h eden.h upload.h trust_anchors.h

$(ELF): $(SRCS) $(HEADERS) $(BEARSSL_LIB)
	$(CC) $(CFLAGS) -I$(BEARSSL)/inc -o $@ $(SRCS) $(BEARSSL_LIB) -lSceSystemService -lkernel_sys

build/bearssl/%.o: $(BEARSSL)/src/%.c
	@mkdir -p $(dir $@)
	@$(CC) -std=c11 -D_DEFAULT_SOURCE -w -O2 -I$(BEARSSL)/inc -I$(BEARSSL)/src -c -o $@ $<

$(BEARSSL_LIB): $(BEARSSL_OBJ)
	rm -f $@
	$(AR) rcs $@ $^

clean:
	rm -rf $(ELF) build

test: $(ELF)
	$(PS5_DEPLOY) -h $(PS5_HOST) -p $(PS5_PORT) $^


debug: $(ELF)
	gdb-multiarch \
	-ex "set architecture i386:x86-64" \
	-ex "target extended-remote $(PS5_HOST):2159" \
	-ex "file $(ELF)" \
	-ex "remote put $(ELF) /data/$(ELF)" \
	-ex "set remote exec-file /data/$(ELF)" \
	-ex "start"
