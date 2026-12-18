# Page finding check

How well the Scan screen finds the page in a photo, on made-up photos with
known corners.

```sh
target/release/hc scan flatten PHOTO.jpg /tmp/flat.jpg   # a straight page
python3 tools/page-finding/make_photos.py /tmp/flat.jpg /tmp/photos 7
python3 tools/page-finding/score.py target/release/hc /tmp/photos -v
```

Needs numpy and Pillow. On the 0.3 page finder (seeds 7 and 11): 36 of 37
and 37 of 37 pages found; the 0.2 finder found 22 of 37 on seed 11 and
failed on every pale or white table.
