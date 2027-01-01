// What's particular to VersityGW. This file and the "services" in app.json are all that changes for another server
// that speaks S3.
//
// It keeps each object as a file by the object's own name, so names that are fine in a bucket would meet on the disk:
// "a" and "a/b" would be a file and a folder, and a Mac takes "A" and "a" for the same. So the files get names that
// never meet, sort as the keys do, and still read well: `Trips/2026/beach_1.jpg` is `=trips.~/2026.~/beach_1.jpg`.

/** The user in ROOT_ACCESS_KEY_ID, the region, and the one bucket of the server that all of ours are folders in. */
export const server = { user: "cell", region: "us-east-1", bucket: "cell" };

/** A folder's name ends with this, and no file's does. It sorts after "." and before "0", just like "/". */
const FOLDER = ".~/";
/** A name that's too long for one file goes on in a folder. */
const MORE = ",/-", LONGEST = 200;
/** What a key that ends with "/" is called in its folder. */
const ITSELF = "!";
/** A Mac's paths can have 1024 characters, and the folders above take some. */
const MOST = 800;

const number = (n: number, base: number, size: number) => n.toString(base).padStart(size, "0");
/** One character of a key. What a character becomes sorts as the character did, among all the others. */
function written(c: string): string {
  const n = c.codePointAt(0)!;
  if (/[a-z0-9._`-]/.test(c)) return c;
  if (n < 0x2d) return `!${number(n, 16, 2)}`;
  if (n <= 0x40) return `=${n - 0x3a}`;
  if (/[A-Z]/.test(c)) return `=${c.toLowerCase()}`;
  return n < 0x61 ? `={${number(n, 16, 2)}` : `{${number(n, 36, 4)}`;
}

/** What the names of all keys start with that start with this. */
export function start(key: string): string {
  let all = "", long = 0;
  for (const c of key) {
    if (long >= LONGEST) { all += MORE; long = 0; }
    const w = c === "/" ? FOLDER : written(c);
    all += w;
    long = c === "/" ? 0 : long + w.length;
  }
  return all;
}

/** The name of a key on the server. */
export const place = (key: string) => start(key) + (key.endsWith("/") ? ITSELF : "");
export const fits = (place: string) => place.length <= MOST;

/** The key that has this name, or null if something else made it. Of a folder, what the keys in it start with. */
export function key(place: string): string | null {
  const text = place.replace(/!$/, "").replaceAll(MORE, ""), read = /\.~\/|!([0-9a-f]{2})|=([0-6])|=([a-z])|=\{([0-9a-f]{2})|\{([0-9a-z]{4})|[a-z0-9._`-]/y;
  let all = "";
  while (read.lastIndex < text.length) {
    const m = read.exec(text);
    if (!m) return null;
    const [whole, low, mark, big, high, wide] = m;
    all += whole === FOLDER ? "/"
      : low ? String.fromCharCode(parseInt(low, 16))
      : mark ? String.fromCharCode(0x3a + +mark)
      : big ? big.toUpperCase()
      : high ? String.fromCharCode(parseInt(high, 16))
      : wide ? String.fromCodePoint(Math.min(parseInt(wide, 36), 0x10ffff))
      : whole;
  }
  return all;
}

/** A folder that only holds the rest of a long name. */
export const isMore = (folder: string) => folder.endsWith(MORE.slice(0, -1));
