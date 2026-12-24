from PIL import Image, ImageDraw, ImageFont
import os, shutil

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SITE_PUBLIC = os.path.join(ROOT, "site", "public")
ASSETS_OUT = os.path.join(SITE_PUBLIC, "assets")
BENCH_OUT = os.path.join(SITE_PUBLIC, "benchmarks")

os.makedirs(ASSETS_OUT, exist_ok=True)
os.makedirs(BENCH_OUT, exist_ok=True)

# 1. Favicon & icons
shutil.copy2(os.path.join(ROOT, "assets", "seadive.ico"), os.path.join(SITE_PUBLIC, "favicon.ico"))
shutil.copy2(os.path.join(ROOT, "llms.txt"), os.path.join(SITE_PUBLIC, "llms.txt"))

icon = Image.open(os.path.join(ROOT, "assets", "seadive-icon.png")).convert("RGBA")
icon.resize((64, 64), Image.Resampling.LANCZOS).save(os.path.join(SITE_PUBLIC, "favicon.png"), optimize=True)
icon.resize((180, 180), Image.Resampling.LANCZOS).save(os.path.join(SITE_PUBLIC, "apple-touch-icon.png"), optimize=True)
icon.resize((256, 256), Image.Resampling.LANCZOS).save(os.path.join(ASSETS_OUT, "seadive-icon.webp"), "WEBP", quality=92, method=6)

# 2. Optimize logo (2.5 MiB -> tiny crisp WebP)
logo = Image.open(os.path.join(ROOT, "assets", "seadive_logo.png")).convert("RGBA")
logo.resize((512, 512), Image.Resampling.LANCZOS).save(os.path.join(ASSETS_OUT, "seadive-logo.webp"), "WEBP", quality=90, method=6)

# 3. Cursor icon
shutil.copy2(os.path.join(ROOT, "assets", "cursor.png"), os.path.join(ASSETS_OUT, "cursor.png"))

# 4. Convert screenshots to crisp WebP
ss_dir = os.path.join(ROOT, "assets", "screenshots")
for name in sorted(os.listdir(ss_dir)):
    if name.endswith(".png"):
        im = Image.open(os.path.join(ss_dir, name))
        if im.width > 1600:
            ratio = 1600 / im.width
            im = im.resize((1600, int(im.height * ratio)), Image.Resampling.LANCZOS)
        out = os.path.join(ASSETS_OUT, name.replace(".png", ".webp"))
        im.save(out, "WEBP", quality=86, method=6)

# 5. Copy onboarding GIFs
for g in ("onboarding-gui.gif", "onboarding-tui.gif"):
    shutil.copy2(os.path.join(ROOT, "assets", g), os.path.join(ASSETS_OUT, g))

# 6. Copy benchmark SVGs
bench_src = os.path.join(ROOT, "BENCHMARKS", "assets")
for name in sorted(os.listdir(bench_src)):
    if name.endswith(".svg"):
        shutil.copy2(os.path.join(bench_src, name), os.path.join(BENCH_OUT, name))

# 7. Generate crisp 1200x630 OpenGraph social card in Obsidian Slate
og = Image.new("RGB", (1200, 630), (17, 19, 23))
draw = ImageDraw.Draw(og)
for x in range(0, 1200, 60):
    draw.line([(x, 0), (x, 630)], fill=(28, 32, 40), width=1)
for y in range(0, 630, 60):
    draw.line([(0, y), (1200, y)], fill=(28, 32, 40), width=1)
# Soft mineral sea-teal bar
draw.rectangle([(72, 72), (168, 76)], fill=(79, 179, 184))
small_icon = icon.resize((112, 112), Image.Resampling.LANCZOS)
og.paste(small_icon, (72, 122), small_icon)

def load_font(paths, size):
    for p in paths:
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()

f_title = load_font([r"C:\Windows\Fonts\segoeuib.ttf", r"C:\Windows\Fonts\arialbd.ttf"], 78)
f_sub = load_font([r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf"], 32)
f_mono = load_font([r"C:\Windows\Fonts\CascadiaMono.ttf", r"C:\Windows\Fonts\consola.ttf"], 22)
f_lbl = load_font([r"C:\Windows\Fonts\CascadiaMono.ttf", r"C:\Windows\Fonts\consola.ttf"], 16)

draw.text((212, 128), "Seadive", fill=(236, 238, 242), font=f_title)
draw.text((72, 286), "A native Windows computer-use runtime,", fill=(172, 180, 194), font=f_sub)
draw.text((72, 332), "built in Rust.", fill=(79, 179, 184), font=f_sub)

metrics = [("8.28 MiB", "IDLE RAM"), ("0.00%", "IDLE CPU"), ("0.41 ms", "P50 DISPATCH"), ("79.7%", "CACHE HIT")]
for i, (val, lbl) in enumerate(metrics):
    mx = 72 + i * 268
    draw.rectangle([(mx, 444), (mx + 242, 548)], fill=(28, 32, 40), outline=(41, 47, 59), width=1)
    draw.text((mx + 22, 464), val, fill=(236, 238, 242), font=f_mono)
    draw.text((mx + 22, 508), lbl, fill=(138, 147, 163), font=f_lbl)

og.save(os.path.join(SITE_PUBLIC, "og-image.png"), optimize=True)

total = sum(os.path.getsize(os.path.join(r, f)) for r, _, fs in os.walk(SITE_PUBLIC) for f in fs)
print(f"Total public assets size: {total / (1024*1024):.2f} MiB")
for f in sorted(os.listdir(ASSETS_OUT)):
    sz = os.path.getsize(os.path.join(ASSETS_OUT, f)) / 1024
    print(f"  {f}: {sz:.1f} KiB")
