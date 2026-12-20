use std::io;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use image::imageops::FilterType;
use image::{GenericImageView, ImageReader};

use crate::cmd::library::generate::config::Config;
use crate::cmd::library::generate::task::{CleanupScope, Task};
use crate::cmd::library::manifest::icon::Icon;
use crate::cmd::library::manifest::item::Item;
use crate::cmd::library::manifest::library::Library;
use crate::utils::{create_parent_directory, delete_file};

/// Counter used to give each Inkscape run its own application ID.
static INKSCAPE_RUN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Return a tag that is unique per Inkscape run within this machine.
///
/// Inkscape registers itself on D-Bus as `org.inkscape.Inkscape`. When several
/// instances start at the same time they compete for that name, and Inkscape
/// can abort with `Gio::DBus::Error`. `--app-id-tag` makes each instance
/// register `org.inkscape.Inkscape.<tag>` instead, so parallel runs do not
/// interfere. The tag must be a valid D-Bus name element: it starts with a
/// letter and only holds letters, digits and underscores.
fn next_inkscape_app_id_tag() -> String {
    let run = INKSCAPE_RUN_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("plantuml_generator_{}_{}", std::process::id(), run)
}

pub struct ItemIconTask {
    /// The URN of the Item.
    item_urn: String,
    /// The path of the source image file.
    full_source_image: String,
    /// The path of the destination image file.
    pub full_destination_image: String,
    /// The height of the destination icon.
    destination_icon_height: u32,
    /// The command/path of the inkscape binary.
    inkscape_binary: String,
}

impl ItemIconTask {
    pub fn create(
        config: &Config,
        library: &Library,
        item: &Item,
        icon: &Icon,
        full_source_image: &str,
    ) -> Result<ItemIconTask> {
        let full_destination_image = match Path::new(&config.output_directory)
            .join(icon.get_icon_path(&item.urn, &library.customization.icon_format))
            .as_path()
            .to_str()
        {
            None => {
                return Err(anyhow::Error::msg(
                    "unable to get destination path".to_string(),
                ));
            }
            Some(v) => v.to_string(),
        };
        Ok(ItemIconTask {
            item_urn: item.urn.value.clone(),
            full_source_image: full_source_image.to_string(),
            full_destination_image,
            destination_icon_height: library.customization.icon_height,
            inkscape_binary: config.inkscape_binary.clone(),
        })
    }
    fn generate_icon_with_inkscape(&self) -> Result<()> {
        log::debug!(
            "generate the icon {} to {} with inkscape",
            self.full_source_image,
            self.full_destination_image
        );

        // generate the icon
        let output = Command::new(&self.inkscape_binary)
            .arg(format!("--app-id-tag={}", next_inkscape_app_id_tag()))
            .arg(&self.full_source_image)
            .arg(format!("--export-filename={}", self.full_destination_image))
            .arg(format!("--export-height={}", self.destination_icon_height))
            .output()
            .map_err(|e| {
                anyhow::Error::new(e).context(format!(
                    "unable to generate {}",
                    self.full_destination_image
                ))
            })?;

        // check generation worked
        match output.status.success() {
            true => Ok(()),
            false => {
                io::stdout().write_all(&output.stdout).map_err(|e| {
                    anyhow::Error::new(e).context("unable to write stdout".to_string())
                })?;
                io::stderr().write_all(&output.stderr).map_err(|e| {
                    anyhow::Error::new(e).context("unable to write stderr".to_string())
                })?;
                Err(anyhow::Error::msg("failed to create the icon".to_string()))
            }
        }
    }
    fn generate_icon_with_builtin_library(&self) -> Result<()> {
        log::debug!(
            "generate the icon {} to {} with built library",
            self.full_source_image,
            self.full_destination_image
        );

        // get a handler on the source icon
        let image = ImageReader::open(&self.full_source_image)
            .map_err(|e| {
                anyhow::Error::new(e).context(format!("unable to open {}", self.full_source_image))
            })?
            .decode()
            .map_err(|e| {
                anyhow::Error::new(e)
                    .context(format!("unable to decode {}", self.full_source_image))
            })?;

        // compute the width of the sprite icon
        let (width, height) = image.dimensions();
        let destination_icon_width = self.destination_icon_height * width / height;

        // generate the sprite icon
        image
            .resize(
                destination_icon_width,
                self.destination_icon_height,
                FilterType::Triangle,
            )
            .save(&self.full_destination_image)
            .map_err(|e| {
                anyhow::Error::new(e)
                    .context(format!("unable to save {}", self.full_destination_image))
            })?;

        Ok(())
    }
}

impl Task for ItemIconTask {
    fn cleanup(&self, _scopes: &[CleanupScope]) -> Result<()> {
        log::debug!("{} - ItemIconTask - cleanup", self.item_urn);
        if CleanupScope::ItemIcon.is_included_in(_scopes) {
            delete_file(Path::new(self.full_destination_image.as_str()))?;
        }
        Ok(())
    }

    fn create_resources(&self) -> Result<()> {
        log::debug!("{} - ItemIconTask - create resources", self.item_urn);

        let icon_destination_path = Path::new(&self.full_destination_image);

        // skip early when generation not required
        if icon_destination_path.exists() {
            return Ok(());
        }

        // create the parent directory
        create_parent_directory(icon_destination_path)?;

        // resolve the icon source extension
        let icon_source_extension = match Path::new(&self.full_source_image).extension() {
            None => Err(anyhow::Error::msg(
                "unable to get the extension of the icon source".to_string(),
            )),
            Some(s) => Ok(s.to_str().unwrap_or_default().to_string()),
        }?;

        // generate the icon
        if icon_source_extension.eq("svg") {
            // generate with inkscape when the source is an SVG
            self.generate_icon_with_inkscape()?;
        } else {
            // generate with built-in library when the source is an SVG
            self.generate_icon_with_builtin_library()?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod test {
    use crate::cmd::library::generate::config::Config;

    use super::*;

    #[test]
    fn test_inkscape_app_id_tag_is_unique_and_valid() {
        let first = next_inkscape_app_id_tag();
        let second = next_inkscape_app_id_tag();
        assert_ne!(first, second);
        for tag in [first, second] {
            assert!(tag.starts_with(|c: char| c.is_ascii_alphabetic()));
            assert!(tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        }
    }

    #[test]
    fn test_create_resources_with_inkscape() {
        let config = Config::default();
        let generator = ItemIconTask {
            item_urn: "PackageA/ModuleB/FamilyC/ItemD".to_string(),
            full_source_image: "test/raw/eip/MessageConstruction__MessageExpiration.svg"
                .to_string(),
            full_destination_image: "target/tests/item_icon/output.png".to_string(),
            destination_icon_height: 50,
            inkscape_binary: config.inkscape_binary,
        };
        generator.cleanup(&[CleanupScope::All]).unwrap();
        generator.create_resources().unwrap();
        assert!(Path::new("target/tests/item_icon/output.png").exists());
        generator.cleanup(&[CleanupScope::All]).unwrap();
        assert!(!Path::new("target/tests/item_icon/output.png").exists());
        generator.create_resources().unwrap();
        assert!(Path::new("target/tests/item_icon/output.png").exists());
    }

    #[test]
    fn test_create_resources_with_builtin_library() {
        let config = Config::default();
        let generator = ItemIconTask {
            item_urn: "PackageA/ModuleB/FamilyC/ItemD".to_string(),
            full_source_image: "test/original_icon.png".to_string(),
            full_destination_image: "target/tests/item_icon/output_with_builtin.png".to_string(),
            destination_icon_height: 50,
            inkscape_binary: config.inkscape_binary,
        };
        generator.cleanup(&[CleanupScope::All]).unwrap();
        generator.create_resources().unwrap();
        assert!(Path::new("target/tests/item_icon/output_with_builtin.png").exists());
        generator.cleanup(&[CleanupScope::All]).unwrap();
        assert!(!Path::new("target/tests/item_icon/output_with_builtin.png").exists());
        generator.create_resources().unwrap();
        assert!(Path::new("target/tests/item_icon/output_with_builtin.png").exists());
    }
}
