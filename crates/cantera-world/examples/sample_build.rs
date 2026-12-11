//! A small castle that exercises every Phase 1 feature, written to
//! `local/world-sample.litematic` and `local/world-sample.schem` for a
//! check in Litematica and WorldEdit.
//!
//! `cargo run -p cantera-world --example sample_build`

use cantera_core::version::find;
use cantera_core::NoReport;
use cantera_world::{
    mix, Axis, BlockId, Cuboid, Cylinder, DVec3, Ellipsoid, IBox, IVec3, Pattern, Result, World,
};

fn block(name: &str) -> Result<BlockId> {
    BlockId::parse(name)
}

fn main() -> Result<()> {
    let mut w = World::new();
    let bricks = mix(
        &[
            (block("stone_bricks")?, 6),
            (block("mossy_stone_bricks")?, 2),
            (block("cracked_stone_bricks")?, 2),
        ],
        11,
    )?;
    let air = Pattern::Block(BlockId::AIR);

    // Courtyard floor and hollow curtain walls, open at the top.
    let (lo, hi) = (IVec3::new(-20, 0, -20), IVec3::new(19, 10, 19));
    w.fill(
        &Cuboid(IBox::new(
            lo - IVec3::new(2, 1, 2),
            IVec3::new(hi.x + 2, -1, hi.z + 2),
        )),
        &Pattern::Block(block("grass_block")?),
    );
    w.fill_hollow(IBox::new(lo, hi), &bricks);
    w.fill(
        &Cuboid(IBox::new(
            lo + IVec3::new(1, 10, 1),
            hi - IVec3::new(1, 0, 1),
        )),
        &air,
    );
    // Battlements: every other block on top of the walls.
    for x in lo.x..=hi.x {
        for z in [lo.z, hi.z] {
            if x % 2 == 0 {
                w.set(
                    IVec3::new(x, hi.y + 1, z),
                    bricks.at(IVec3::new(x, hi.y + 1, z)),
                );
                w.set(
                    IVec3::new(z, hi.y + 1, x),
                    bricks.at(IVec3::new(z, hi.y + 1, x)),
                );
            }
        }
    }

    // Round towers at the corners, hollow, with a cone of spruce on top.
    for corner in [lo, hi, IVec3::new(lo.x, 0, hi.z), IVec3::new(hi.x, 0, lo.z)] {
        let base = IVec3::new(corner.x, 0, corner.z);
        let tower = Cylinder {
            base,
            axis: Axis::Y,
            radius: 4.5,
            length: 16,
        };
        w.fill(&tower, &bricks);
        w.clear(&Cylinder {
            base: base + IVec3::Y,
            radius: 3.0,
            length: 15,
            ..tower
        });
        for (i, r) in [4.5, 3.5, 2.5, 1.5, 0.5].into_iter().enumerate() {
            w.fill(
                &Cylinder {
                    base: base + IVec3::new(0, 16 + i as i32, 0),
                    axis: Axis::Y,
                    radius: r,
                    length: 1,
                },
                &Pattern::Block(block("spruce_planks")?),
            );
        }
    }

    // Keep in the middle with a glass dome.
    let keep = IBox::new(IVec3::new(-6, 0, -6), IVec3::new(5, 14, 5));
    w.fill_hollow(keep, &bricks);
    let dome = Ellipsoid {
        center: DVec3::new(0.0, 15.0, 0.0),
        radii: DVec3::new(6.0, 5.0, 6.0),
    };
    w.fill(&dome, &Pattern::Block(block("light_blue_stained_glass")?));
    w.clear(&Ellipsoid {
        radii: dome.radii - 1.0,
        ..dome
    });
    w.fill(
        &Cuboid(IBox::new(IVec3::new(-5, 14, -5), IVec3::new(4, 14, 4))),
        &air,
    );

    // A door in the south wall and steps up to it.
    w.clear(&Cuboid(IBox::new(
        IVec3::new(-2, 0, hi.z),
        IVec3::new(1, 4, hi.z),
    )));
    let stairs = block("stone_brick_stairs[facing=north,half=bottom]")?;
    for x in -2..=1 {
        w.line(
            IVec3::new(x, -1, hi.z + 3),
            IVec3::new(x, -1, hi.z + 1),
            &Pattern::Block(stairs),
        );
    }
    // Torches inside the gate.
    let torch = Pattern::Block(block("wall_torch[facing=north]")?);
    w.line(
        IVec3::new(-3, 3, hi.z - 1),
        IVec3::new(-3, 3, hi.z - 1),
        &torch,
    );
    w.line(
        IVec3::new(2, 3, hi.z - 1),
        IVec3::new(2, 3, hi.z - 1),
        &torch,
    );

    let mc = find("1.21.11")?;
    std::fs::create_dir_all("local")?;
    for path in ["local/world-sample.litematic", "local/world-sample.schem"] {
        let summary = w.save(path.as_ref(), mc, None, &NoReport)?;
        println!(
            "{path}: {} blocks in {:?}",
            summary.total_blocks,
            summary.region.size()
        );
    }
    Ok(())
}
