# rndr_character

Make people for games: their build and face, hair and clothes, bones, materials and moves.
What comes out is an ordinary `.glb` file.

```rust
use rndr_character::{Build, Cut, Finish, Garment, Hair, Person};

let mut nix = Person {
    build: Build { man: 0.0, tall: 1.68, muscle: 0.6, ..Build::default() },
    hair: Some(Hair::Ponytail),
    clothes: vec![
        Garment::new(Cut::Tank, Finish::cloth(0.9, 0.3, 0.5)),
        Garment::new(Cut::Leggings, Finish::cloth(0.1, 0.1, 0.12)),
        Garment::new(Cut::Boots, Finish::leather(0.1, 0.1, 0.1)),
    ],
    ..Person::default()
};
nix.build.set("Jaw width", -0.3);
let file: Vec<u8> = nix.to_glb().unwrap();

// Another day, in something else. Bones and moves stay the same.
let mut nix = Person::from_glb(&file).unwrap();
nix.clothes[0] = Garment::new(Cut::Jacket, Finish::leather(0.4, 0.1, 0.1));
# assert!(nix.model().is_ok());
```

| | |
| --- | --- |
| [`Person`] | Who someone is, as a short list. It is kept in the file, so they can be changed later |
| [`Build`], [`sliders`] | Height, age, muscles and weight, and over 60 details of a face and a body |
| [`Garment`], [`Cut`] | Clothes that fit whoever wears them. The skin below is left out |
| [`Worn`] | Hair, clothes and the like from a `.glb` or `.fbx`, fitted to each person |
| [`Character`] | All that it is made of, to change by hand: a [`Mesh`], a [`Rig`], [`Material`]s and [`Motion`]s |

Everyone can idle, walk, run, jump, punch, kick, spin, slash, slam, block, be hurt and
cheer. The bones have the names of Mixamo, so animations from there work too.

## By hand

[`Character::read`] opens any model to change it. Points and faces keep their ids while
others come and go, and shapes are kept as what they move.

- [`Rig::add_bone`], [`Rig::set_parent`] and [`Rig::remove_bone`] change the bones.
- [`Rig::bind`] works out what each bone moves, [`Rig::take_weights`] takes that from
  something else, and [`Rig::paint`] changes it with a brush. A point always has four bones
  at most, with shares that add up to 1.
- A [`Material`] has a colour, how metallic and rough it is, and [`Maps`].

## The data

The body, its shapes and bones are data of MakeHuman that was released as CC0. See
[`data/LICENSE.md`](https://github.com/EntasisLabs/rndr/blob/main/crates/rndr_character/data/LICENSE.md).
Everyone made here is an adult, and wears at least a plain top and shorts.
