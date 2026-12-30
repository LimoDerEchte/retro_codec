// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The same calculation as `count_votes` in search.rs.

const X_FACTOR: u32 = 0x9E3779B1u;
const Y_FACTOR: u32 = 0x85EBCA77u;
const BUCKET_FACTOR: u32 = 0x2545F491u;
const REACH: u32 = 64u;
const SPAN: u32 = 129u;
const END: u32 = 0xFFFFu;

// Layout of `job`, as written by `write_job` in gpu.rs.
const BUCKETS_AT: u32 = 4u;
const PIXELS_AT: u32 = 3076u;

// Width, height, start of the entries, job number;
// 1024 buckets with two filter words and the first entry;
// two pixels per word without gaps between the rows;
// entries with hash, position (x in the lower half) and next entry.
@group(0) @binding(0) var<storage, read> job: array<u32>;
@group(0) @binding(1) var<storage, read_write> hashes: array<u32>;
// One counter per offset, then the receipt for the job number.
@group(0) @binding(2) var<storage, read_write> votes: array<atomic<u32>>;

fn pixel(i: u32) -> u32 {
    return (job[PIXELS_AT + (i >> 1u)] >> ((i & 1u) * 16u)) & 0xFFFFu;
}

// Hashes the eight pixels to the right of every position.
@compute @workgroup_size(8, 8)
fn hash_rows(@builtin(global_invocation_id) at: vec3<u32>) {
    let width = job[0];
    let columns = width - 7u;
    if at.x >= columns || at.y >= job[1] {
        return;
    }
    let first = at.y * width + at.x;
    var hash = 0u;
    for (var i = 8u; i > 0u; i--) {
        hash = hash * X_FACTOR + pixel(first + i - 1u);
    }
    hashes[at.y * columns + at.x] = hash;
}

// Joins the hashes of eight rows, looks for equal blocks and votes.
@compute @workgroup_size(8, 8)
fn vote(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x == 0u && at.y == 0u {
        atomicStore(&votes[SPAN * SPAN], job[3] * X_FACTOR);
    }
    let columns = job[0] - 7u;
    if at.x >= columns || at.y >= job[1] - 7u {
        return;
    }
    var hash = 0u;
    for (var i = 8u; i > 0u; i--) {
        hash = hash * Y_FACTOR + hashes[(at.y + i - 1u) * columns + at.x];
    }
    let key = hash * BUCKET_FACTOR;
    let bucket = BUCKETS_AT + (key >> 22u) * 3u;
    let bit = (key >> 16u) & 63u;
    if ((job[bucket + (bit >> 5u)] >> (bit & 31u)) & 1u) == 0u {
        return;
    }
    var next = job[bucket + 2u];
    while next != END {
        let entry = job[2] + next * 3u;
        if job[entry] == hash {
            let block = job[entry + 1u];
            // Offsets below -64 wrap around and are larger than the span too.
            let x = at.x + REACH - (block & 0xFFFFu);
            let y = at.y + REACH - (block >> 16u);
            if x < SPAN && y < SPAN {
                atomicAdd(&votes[y * SPAN + x], 1u);
            }
        }
        next = job[entry + 2u];
    }
}
