function initSettingsGallery() {
    document.addEventListener("DOMContentLoaded", () => {
      const galleryControls = [];

      async function reloadOpenGalleries() {
        await Promise.all(galleryControls
          .filter((control) => !control.gallery.classList.contains("hidden"))
          .map((control) => control.loadGallery()));
      }

      function setupFallbackImageControl({
        kind, uploadId, inputId, pathId, openId, galleryId, label,
      }) {
        const upload = document.getElementById(uploadId);
        const pathInput = document.getElementById(inputId);
        const openButton = document.getElementById(openId);
        const gallery = document.getElementById(galleryId);
        if (!upload || !pathInput || !openButton || !gallery) return null;

        const control = { kind, gallery, loadGallery: null };

        control.loadGallery = async () => {
          gallery.innerHTML = "Loading images …";
          try {
            const response = await fetch(`/api/fallback-images?kind=${encodeURIComponent(kind)}`);
            const data = await response.json();
            if (!response.ok || !data.ok) throw new Error(data.error || "Error");

            const images = data.images || [];
            if (!images.length) {
              gallery.innerHTML = "<p>No fallback images available.</p>";
              return;
            }

            gallery.replaceChildren();
            images.forEach((image) => {
              const item = document.createElement("div");
              const selected = image.path === pathInput.value;
              item.className = `gallery-item selectable${selected ? " current" : ""}`;
              item.tabIndex = 0;
              item.setAttribute("role", "button");
              item.setAttribute("aria-label", `Use ${image.filename} as ${label}`);

              const thumbnail = document.createElement("img");
              thumbnail.src = image.url;
              thumbnail.alt = image.filename;

              const name = document.createElement("div");
              name.className = "gallery-filename";
              name.textContent = image.filename;

              const selectImage = () => {
                setSelectedImagePath(inputId, pathId, image.path);
                gallery.querySelectorAll(".gallery-item").forEach((entry) => entry.classList.remove("current"));
                item.classList.add("current");
                showToast(`${label} selected: ${image.filename}`);
              };

              item.addEventListener("click", selectImage);
              item.addEventListener("keydown", (event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  selectImage();
                }
              });

              const deleteButton = document.createElement("button");
              deleteButton.type = "button";
              deleteButton.className = "gallery-delete";
              deleteButton.textContent = "Delete";
              deleteButton.addEventListener("click", async (event) => {
                event.stopPropagation();
                if (!confirm(`Delete "${image.filename}"?`)) return;

                const fileRef = (image.delete_ref || image.filename)
                  .split("/").map(encodeURIComponent).join("/");
                const response = await fetch(`/api/fallback-image/${fileRef}`, {
                  method: "DELETE",
                });
                const result = await response.json().catch(() => ({}));
                if (!response.ok || !result.ok) {
                  showToast("Deletion failed: " + (result.error || "unknown error"), true);
                  return;
                }

                galleryControls.forEach((entry) => {
                  const selectedInput = document.getElementById(entry.inputId);
                  if (selectedInput?.value === image.path) {
                    setSelectedImagePath(entry.inputId, entry.pathId, "");
                  }
                });
                await reloadOpenGalleries();
                showToast(`Deleted ${image.filename}.`);
              });

              item.append(thumbnail, name, deleteButton);
              gallery.appendChild(item);
            });
          } catch (error) {
            console.error(error);
            gallery.innerHTML = "<p>Error loading gallery.</p>";
          }
        };

        control.inputId = inputId;
        control.pathId = pathId;
        galleryControls.push(control);

        upload.addEventListener("change", async (event) => {
          const file = event.target.files?.[0];
          if (!file) return;

          const formData = new FormData();
          formData.append("file", file);
          try {
            const response = await fetch(`/api/fallback-image?kind=${encodeURIComponent(kind)}`, {
              method: "POST",
              body: formData,
            });
            const data = await response.json();
            if (!response.ok || !data.ok || !data.image_path) {
              throw new Error(data.error || "unknown error");
            }
            setSelectedImagePath(inputId, pathId, data.image_path);
            upload.value = "";
            await reloadOpenGalleries();
            showToast(`${label} uploaded and selected.`);
          } catch (error) {
            console.error(error);
            showToast(`Upload failed: ${error.message || "network error"}`, true);
          }
        });

        openButton.addEventListener("click", async () => {
          gallery.classList.toggle("hidden");
          openButton.textContent = gallery.classList.contains("hidden") ? "Open gallery" : "Close gallery";
          if (!gallery.classList.contains("hidden")) await control.loadGallery();
        });

        return control;
      }

      const fontUpload = document.getElementById("fontUpload");
      const fontPathInput = document.getElementById("imageFontPath");
      const openFontGallery = document.getElementById("openFontGallery");
      const fontGallery = document.getElementById("fontGallery");

      // If the Rust rasterizer cannot render a particular font, let the browser
      // draw that font instead of leaving a broken image in the gallery.
      async function showBrowserFontPreview(img, font) {
        const canvas = document.createElement("canvas");
        canvas.width = 540;
        canvas.height = 132;
        canvas.setAttribute("role", "img");
        canvas.setAttribute("aria-label", img.alt);
        const ctx = canvas.getContext("2d");
        if (!ctx) return;

        ctx.fillStyle = "#121219";
        ctx.fillRect(0, 0, 540, 132);
        img.replaceWith(canvas);
        try {
          const family = `VinylPiPreviewFallback${Date.now()}${Math.floor(Math.random() * 1e6)}`;
          const face = new FontFace(family, `url("${font.url}")`);
          await face.load();
          document.fonts.add(face);
          ctx.textBaseline = "top";
          ctx.fillStyle = "#f8f6fa";
          ctx.font = `30px "${family}"`;
          ctx.fillText("VINYLPI64", 22, 20);
          ctx.fillStyle = "#f5c542";
          ctx.font = `18px "${family}"`;
          ctx.fillText("NOW PLAYING  •  SIDE B  •  01:23", 22, 76);
        } catch (error) {
          console.warn("Font preview unavailable", font.filename, error);
          ctx.fillStyle = "#b1abbb";
          ctx.font = "16px monospace";
          ctx.fillText("Preview unavailable", 22, 46);
        }
        ctx.fillStyle = "#3a3644";
        ctx.fillRect(22, 112, 496, 1);
        ctx.fillStyle = "#b1abbb";
        ctx.font = "10px monospace";
        ctx.textAlign = "right";
        ctx.fillText(font.name || font.filename, 518, 116);
      }

      async function loadFontGallery() {
        if (!fontGallery || !fontPathInput) return;
        fontGallery.innerHTML = "Loading fonts …";
        try {
          const response = await fetch("/api/fonts", { cache: "no-store" });
          const data = await response.json();
          if (!response.ok || !data.ok) throw new Error(data.error || "Error");

          const fonts = data.fonts || [];
          if (!fonts.length) {
            fontGallery.innerHTML = "<p>No fonts available.</p>";
            return;
          }

          fontGallery.replaceChildren();
          fonts.forEach((font) => {
            const item = document.createElement("div");
            const selected = font.path === fontPathInput.value;
            item.className = `font-gallery-item${selected ? " current" : ""}`;
            item.tabIndex = 0;
            item.setAttribute("role", "button");
            item.setAttribute("aria-label", `Use font ${font.name || font.filename}`);

            const preview = document.createElement("img");
            // Bump the version when preview generation changes so old 320x40
            // images are not reused from the browser cache after an update.
            preview.alt = `Preview of ${font.name || font.filename}`;
            preview.loading = "lazy";
            preview.onerror = () => { void showBrowserFontPreview(preview, font); };
            preview.src = `${font.preview_url}?v=2`;

            const meta = document.createElement("div");
            meta.className = "font-gallery-meta";
            const name = document.createElement("strong");
            name.textContent = font.name || font.filename;
            const filename = document.createElement("span");
            filename.textContent = font.filename;
            meta.append(name, filename);

            const selectFont = () => {
              setSelectedFontPath(font.path);
              renderDisplayPreview();
              fontGallery.querySelectorAll(".font-gallery-item").forEach((entry) => entry.classList.remove("current"));
              item.classList.add("current");
              showToast(`Font selected: ${font.name || font.filename}`);
            };

            item.addEventListener("click", selectFont);
            item.addEventListener("keydown", (event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                selectFont();
              }
            });

            item.append(preview, meta);

            if (font.deletable) {
              const deleteButton = document.createElement("button");
              deleteButton.type = "button";
              deleteButton.className = "gallery-delete";
              deleteButton.textContent = "Delete";
              deleteButton.addEventListener("click", async (event) => {
                event.stopPropagation();
                if (!confirm(`Delete font "${font.filename}"?`)) return;

                const response = await fetch(`/api/font/${encodeURIComponent(font.filename)}`, { method: "DELETE" });
                const result = await response.json().catch(() => ({}));
                if (!response.ok || !result.ok) {
                  showToast("Deletion failed: " + (result.error || "unknown error"), true);
                  return;
                }
                await loadConfig();
                await loadFontGallery();
                showToast(`Deleted ${font.filename}.`);
              });
              item.appendChild(deleteButton);
            }
            fontGallery.appendChild(item);
          });
        } catch (error) {
          console.error(error);
          fontGallery.innerHTML = "<p>Error loading font gallery.</p>";
        }
      }

      openFontGallery?.addEventListener("click", async () => {
        if (!fontGallery) return;
        fontGallery.classList.toggle("hidden");
        openFontGallery.textContent = fontGallery.classList.contains("hidden")
          ? "Open font gallery"
          : "Close font gallery";
        if (!fontGallery.classList.contains("hidden")) await loadFontGallery();
      });

      fontUpload?.addEventListener("change", async (event) => {
        const file = event.target.files?.[0];
        if (!file) return;
        const formData = new FormData();
        formData.append("file", file);
        try {
          const response = await fetch("/api/font", { method: "POST", body: formData });
          const data = await response.json();
          if (!response.ok || !data.ok || !data.font_path) {
            throw new Error(data.error || "unknown error");
          }
          setSelectedFontPath(data.font_path);
          renderDisplayPreview();
          fontUpload.value = "";
          if (fontGallery && !fontGallery.classList.contains("hidden")) await loadFontGallery();
          showToast("Font uploaded and selected.");
        } catch (error) {
          console.error(error);
          showToast(`Font upload failed: ${error.message || "network error"}`, true);
        }
      });

      setupFallbackImageControl({
        kind: "normal",
        uploadId: "fallbackUpload",
        inputId: "fallbackImage",
        pathId: "fallbackImagePath",
        openId: "openFallbackGallery",
        galleryId: "fallbackGallery",
        label: "Fallback image",
      });
      setupFallbackImageControl({
        kind: "turn",
        uploadId: "sideFlipUpload",
        inputId: "sideFlipImage",
        pathId: "sideFlipImagePath",
        openId: "openSideFlipGallery",
        galleryId: "sideFlipGallery",
        label: "Turn-record image",
      });

      ["useDynamicBg", "useDynamicText"].forEach((id) => {
        document.getElementById(id)?.addEventListener("change", () => {
          syncAllManualColorStates();
          renderDisplayPreview();
        });
      });

      ["invertDynamicColors", "imageUppercase"].forEach((id) => {
        document.getElementById(id)?.addEventListener("change", () => renderDisplayPreview());
      });
      ["bgColor", "textColor"].forEach((id) => {
        document.getElementById(id)?.addEventListener("input", () => renderDisplayPreview());
      });

      const reverseDisplayFields = Object.fromEntries(
        Object.entries(DISPLAY_LAYOUT_FIELDS).map(([key, id]) => [id, key]),
      );
      Object.values(DISPLAY_LAYOUT_FIELDS).forEach((id) => {
        const control = document.getElementById(id);
        if (!control) return;
        const eventName = control.type === "checkbox" ? "change" : "input";
        control.addEventListener(eventName, () => {
          syncDisplayDesigner({ changedKey: reverseDisplayFields[id], announce: true });
        });
      });

      document.querySelectorAll("[data-display-preset]").forEach((button) => {
        button.addEventListener("click", () => applyDisplayPreset(button.dataset.displayPreset));
      });
      loadDisplayPreviewTrack();
      [
        "adaptiveSampleEnabled",
        "fallbackEnabled",
        "sideFlipEnabled",
        "discoveryEnabled",
        "useHA",
        "discogsEnabled",
        "vinylAutoWakeEnabled",
        "vinylAudioSleepEnabled",
        "predictionEnabled",
        "spotifyAutoSleepEnabled",
        "pickupUsageEnabled",
      ].forEach((id) => {
        document.getElementById(id)?.addEventListener("change", syncDependentSettingStates);
      });

      document.getElementById("audioDeviceName")?.addEventListener("change", updateAudioDeviceDetails);
      document.getElementById("audioDeviceAdvanced")?.addEventListener("change", () => {
        populateAudioDeviceSelect(availableAudioDevices, document.getElementById("audioDeviceName")?.value || "");
      });
      document.getElementById("refreshAudioDevices")?.addEventListener("click", () => {
        loadAudioDevices(null, { announce: true });
      });
      document.getElementById("scanPixooDevices")?.addEventListener("click", scanPixooDevices);
      document.getElementById("divoomIp")?.addEventListener("change", (event) => {
        selectPixooDevice(event.target.value);
      });
      document.getElementById("discogsConnect")?.addEventListener("click", connectDiscogs);
      document.getElementById("discogsSync")?.addEventListener("click", startDiscogsSync);
      syncDependentSettingStates();
      loadDiscogsStatus();
    });
}
