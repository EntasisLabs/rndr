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
| [`Style`], [`Complexion`] | Whether they are simple, or made to be seen from near, and what is on their face |
| [`Garment`], [`Cut`] | Clothes that fit whoever wears them. The skin below is left out |
| [`Worn`] | Hair, clothes and the like from a `.glb` or `.fbx`, fitted to each person |
| [`Character`] | All that it is made of, to change by hand: a [`Mesh`], a [`Rig`], [`Material`]s and [`Motion`]s |

Everyone can idle, walk, run, jump, punch, kick, spin, slash, slam, block, be hurt and
cheer. The bones have the names of Mixamo, so animations from there work too.

They are alive in all of that. Who stands there blinks and looks around, eyes stay on what
is ahead when the head turns, and a face shows a punch, a hit or a win. Long hair, tails and
the locks beside a face swing on bones of their own, and that is part of the moves, so it is
the same in the studio, in a game and in any program that opens the `.glb`.

## From near

A [`Style::Simple`] person is light enough for a crowd. A [`Style::Real`] one is for a
portrait or a scene with a few of them: hair, brows, lashes and beards are strands, skin has
pores and lets light through, eyes are wet, and clothes have seams, stitches and folds.
Everything else about them stays the same, so it can be changed at any time.

```rust
# use rndr_character::{Complexion, Hair, Person, Style};
let nix = Person {
    style: Style::Real,
    hair: Some(Hair::Bun),
    fringe: 0.8,
    locks: 0.8,
    complexion: Complexion { freckles: 0.4, liner: 0.5, ..Complexion::default() },
    ..Person::default()
};
```

`cargo run --release -p rndr_character --example portrait -- picture.png` makes a picture of
someone like that in a city, and beside it `picture.json`, the scene to open in the studio:
pick **Camera** there, then **Look through**.

## By hand

[`Character::read`] opens any model to change it. Points and faces keep their ids while
others come and go, and shapes are kept as what they move.

- [`Rig::add_bone`], [`Rig::set_parent`] and [`Rig::remove_bone`] change the bones.
- [`Rig::bind`] works out what each bone moves, [`Rig::take_weights`] takes that from
  something else, and [`Rig::paint`] changes it with a brush. A point always has four bones
  at most, with shares that add up to 1.
- A [`Material`] has a colour, how metallic and rough it is, and [`Maps`]. Its [`Stuff`] says
  what light does in it, as in skin or hair.

## The data

The body, its shapes and bones are data of MakeHuman that was released as CC0. See
[`data/LICENSE.md`](https://github.com/EntasisLabs/rndr/blob/main/crates/rndr_character/data/LICENSE.md).
Everyone made here is an adult, and wears at least a plain top and shorts.
