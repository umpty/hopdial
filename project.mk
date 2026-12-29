# Reason in CONTRIBUTING.md.
UNCOVERED := hopdial-app.src.window\.rs$$|hopdial-engine.src.(decoder|sandbox|remote_screen)\.rs$$|hopdial-engine.src.bin.decoder\.rs$$
app := hopdial
binary := hopdial
ENGINE := target/engine
SYSTEM := $(shell uname -s)
MACHINE := $(shell uname -m)
VERSION ?= $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)

ifeq ($(SYSTEM),Darwin)
library := $(ENGINE)/libmpv.2.dylib
else ifeq ($(SYSTEM),Linux)
library :=
else
library := $(ENGINE)/x86_64/libmpv-2.dll
endif

ifneq ($(library),)
export HOPDIAL_LIBMPV ?= $(CURDIR)/$(library)
setup test: $(library)
endif

$(ENGINE)/libmpv.2.dylib:
	engine/fetch.sh "$(ENGINE)" || engine/macos.sh "$(ENGINE)" $(MACHINE)

$(ENGINE)/%/libmpv-2.dll:
	engine/windows.sh "$(ENGINE)" $*

.PHONY: pictures bundle bundle-macos bundle-windows

# The interface in every state, drawn without a window.
pictures:
	rm -rf target/pictures
	mkdir -p target/pictures
	HOPDIAL_PICTURES="$(CURDIR)/target/pictures" cargo test --locked -p hopdial-app draws_every_state

bundle:
	case "$(SYSTEM)" in Darwin) $(MAKE) bundle-macos ;; Linux) ;; *) $(MAKE) bundle-windows ;; esac

bundle-macos: contents := target/bundle/$(app).app/Contents
bundle-macos: notices $(ENGINE)/libmpv.2.dylib
	for arch in arm64 x86_64; do lipo -archs "$(ENGINE)/libmpv.2.dylib" | grep -w $$arch || exit 1; done
	for target in aarch64-apple-darwin x86_64-apple-darwin; do rustup target add $$target && cargo build --release --locked --target $$target || exit 1; done
	rm -rf target/bundle
	mkdir -p "$(contents)/MacOS" "$(contents)/Resources" "$(contents)/Frameworks" dist
	for program in $(binary) $(binary)-decoder; do lipo -create -output "$(contents)/MacOS/$$program" target/aarch64-apple-darwin/release/$$program target/x86_64-apple-darwin/release/$$program || exit 1; done
	cp "$(ENGINE)/libmpv.2.dylib" "$(contents)/Frameworks/"
	cp packaging/Info.plist "$(contents)/Info.plist"
	cp packaging/icon.icns "$(contents)/Resources/icon.icns"
	cp LICENSE NOTICES "$(contents)/Resources/"
	plutil -replace CFBundleShortVersionString -string "$(VERSION)" "$(contents)/Info.plist"
	plutil -replace CFBundleVersion -string "$(VERSION)" "$(contents)/Info.plist"
	plutil -lint "$(contents)/Info.plist"
	codesign --force --sign - "$(contents)/Frameworks/libmpv.2.dylib"
	codesign --force --sign - "$(contents)/MacOS/$(binary)-decoder"
	codesign --force --sign - "target/bundle/$(app).app"
	codesign --verify --strict "target/bundle/$(app).app"
	ln -s /Applications target/bundle/Applications
	hdiutil create -quiet -ov -volname "$(app)" -srcfolder target/bundle -format ULFO "dist/$(binary)-v$(VERSION)-macos-universal.dmg"
	rm -f dist/$(binary)-v$(VERSION)-macos-*.tar.gz

# The archives of the release hold the program alone, which is of no use without its engine.
bundle-windows: $(ENGINE)/x86_64/libmpv-2.dll $(ENGINE)/aarch64/libmpv-2.dll
	set -e; for arch in x86_64 aarch64; do \
		name=$(binary)-v$(VERSION)-windows-$$arch; \
		mkdir -p "target/bundle/$$name" dist; \
		cp "$(ENGINE)/$$arch/libmpv-2.dll" "target/bundle/$$name/"; \
		(cd target/bundle && 7z a "../../dist/$$name.zip" "$$name" > /dev/null); \
	done
