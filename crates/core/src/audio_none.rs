// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Sem som (Android): o aparelho acessado não manda nem toca som pelo Elo. A
//! biblioteca de som (cpal) exige o AAudio, que só existe a partir do Android
//! 8, e o Elo no Android vai a partir do 7.

const NONE: &str = "o som não passa pelo Elo neste aparelho";

pub struct Capture;

impl Capture {
    pub fn open() -> Result<Self, String> {
        Err(NONE.into())
    }

    pub fn read(&mut self, _out: &mut Vec<f32>) {}
}

pub struct Encoder;

impl Encoder {
    pub fn new() -> Result<Self, String> {
        Err(NONE.into())
    }

    pub fn push(&mut self, _pcm: &[f32]) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

pub struct Player;

impl Player {
    pub fn open(_volume: f32) -> Result<Self, String> {
        Err(NONE.into())
    }

    pub fn set_volume(&self, _v: f32) {}

    pub fn push(&mut self, _packet: &[u8]) {}
}
