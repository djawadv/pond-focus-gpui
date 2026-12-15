PREFIX ?= $(HOME)/.local
CARGO ?= cargo

.PHONY: all run test check install uninstall clean

all:
	$(CARGO) build --release

run:
	$(CARGO) run

test:
	$(CARGO) test

check:
	$(CARGO) clippy --all-targets
	$(CARGO) fmt --check

install: all
	install -Dm755 target/release/pond-focus $(DESTDIR)$(PREFIX)/bin/pond-focus
	install -Dm644 packaging/pond-focus.desktop $(DESTDIR)$(PREFIX)/share/applications/pond-focus.desktop
	install -Dm644 assets/pond-focus.svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/pond-focus.svg
	install -Dm644 assets/pond-focus.png $(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/pond-focus.png

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/pond-focus
	rm -f $(DESTDIR)$(PREFIX)/share/applications/pond-focus.desktop
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/pond-focus.svg
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/pond-focus.png

clean:
	$(CARGO) clean
