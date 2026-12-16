PREFIX ?= $(HOME)/.local
CARGO ?= cargo
VERSION ?= 0.1.0

.PHONY: all run test check dist package-arch install uninstall clean

all:
	$(CARGO) build --release --locked

run:
	$(CARGO) run

test:
	$(CARGO) test

check:
	$(CARGO) clippy --all-targets
	$(CARGO) fmt --check

dist:
	@mkdir -p dist
	git ls-files --cached --others --exclude-standard \
		| grep -v '^dist/' \
		| grep -v '^packaging/PKGBUILD$$' \
		| tar -czf dist/pond-focus-$(VERSION).tar.gz \
			--transform='s,^,pond-focus-$(VERSION)/,' -T -

package-arch: dist
	cd packaging && makepkg --clean

install: all
	install -Dm755 target/release/pond-focus $(DESTDIR)$(PREFIX)/bin/pond-focus
	install -Dm644 packaging/pond-focus.desktop $(DESTDIR)$(PREFIX)/share/applications/pond-focus.desktop
	install -Dm644 assets/pond-focus.svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/pond-focus.svg
	install -Dm644 assets/pond-focus.png $(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/pond-focus.png
	install -Dm644 LICENSE $(DESTDIR)$(PREFIX)/share/licenses/pond-focus/LICENSE
	install -Dm644 packaging/LICENSE-pond-shell $(DESTDIR)$(PREFIX)/share/licenses/pond-focus/LICENSE-pond-shell
	install -Dm644 packaging/LICENSE-fonts $(DESTDIR)$(PREFIX)/share/licenses/pond-focus/LICENSE-fonts
	@for font in assets/fonts/*.ttf; do \
		install -Dm644 "$$font" "$(DESTDIR)$(PREFIX)/share/pond-focus/fonts/$$(basename "$$font")"; \
	done

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/pond-focus
	rm -f $(DESTDIR)$(PREFIX)/share/applications/pond-focus.desktop
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/pond-focus.svg
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/pond-focus.png
	rm -f $(DESTDIR)$(PREFIX)/share/licenses/pond-focus/LICENSE
	rm -f $(DESTDIR)$(PREFIX)/share/licenses/pond-focus/LICENSE-pond-shell
	rm -f $(DESTDIR)$(PREFIX)/share/licenses/pond-focus/LICENSE-fonts
	rm -f $(DESTDIR)$(PREFIX)/share/pond-focus/fonts/*.ttf

clean:
	$(CARGO) clean
	rm -rf dist
