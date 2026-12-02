#!/usr/bin/env python3
"""May this upload go? It must leave R2's free allowance unspent: what this
billing cycle has used (Cloudflare's analytics), plus the upload, stays under
the limits below. Without the analytics (no answer, a token without Analytics
read), an upload of a day's catalog alone may go: BLIND_MAX files at most.
usage: r2-budget.py <bucket> <files to upload> <bytes to upload>
Needs CLOUDFLARE_API_TOKEN (or CLOUDFLARE_ANALYTICS_TOKEN, a token with Account
Analytics Read alone, where the upload's token is R2's for one bucket) and
CLOUDFLARE_ACCOUNT_ID. R2_BILLING_DAY: the day
of the month a cycle starts (default 8)."""
import datetime, json, os, sys, urllib.request

# A little under R2's free 1M, 10M and 10 GB: the analytics lag behind.
LIMIT_A, LIMIT_B, LIMIT_BYTES = 900_000, 9_000_000, 9_000_000_000
# Unseen, an upload no larger than a catalog (about 14,500 files): one a day for a month is
# some 450,000 writes, half the free allowance.
BLIND_MAX = 20_000
CLASS_A = {"PutObject", "CopyObject", "ListObjects", "ListBuckets", "PutBucket", "CreateMultipartUpload",
           "UploadPart", "UploadPartCopy", "CompleteMultipartUpload", "ListMultipartUploads", "ListParts"}
CLASS_B = {"GetObject", "HeadObject", "HeadBucket"}


def cycle_start(today, day):
    start = today.replace(day=day)
    if start > today:
        start = (start - datetime.timedelta(days=day + 1)).replace(day=day)
    return start


def room(a, files):
    """How many more uploads of this many files this cycle's writes have room for."""
    return max(0, (LIMIT_A - a) // max(1, files + files // 1000))


def verdict(a, b, stored, files, size):
    """Why not, or None. An upload is one write per file, and one per 1000 listed."""
    why = []
    if a + files + files // 1000 > LIMIT_A:
        why.append(f"writes: {a:,} used + {files:,} is over {LIMIT_A:,}")
    if b > LIMIT_B:
        why.append(f"reads: {b:,} used is over {LIMIT_B:,}")
    if stored + size > LIMIT_BYTES:
        why.append(f"storage: {stored:,} bytes + {size:,} is over {LIMIT_BYTES:,}")
    return "; ".join(why) or None


def blind(files, why):
    """No analytics to go by: a catalog's size may go, more may not."""
    if files > BLIND_MAX:
        sys.exit(f"can't read R2's usage ({why}), and {files:,} files is more than a catalog ({BLIND_MAX:,}): not uploading")
    print(f"can't read R2's usage; {files:,} files is no more than a catalog ({BLIND_MAX:,}), so it goes")


def main():
    bucket, files, size = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    today = datetime.datetime.now(datetime.timezone.utc).date()
    start = cycle_start(today, int(os.environ.get("R2_BILLING_DAY", "8")))
    window = f'datetime_geq:"{start}T00:00:00Z"'
    query = f"""{{viewer{{accounts(filter:{{accountTag:"{os.environ['CLOUDFLARE_ACCOUNT_ID']}"}}){{
      ops:r2OperationsAdaptiveGroups(limit:100,filter:{{{window}}}){{sum{{requests}} dimensions{{actionType}}}}
      stored:r2StorageAdaptiveGroups(limit:1,orderBy:[datetime_DESC],filter:{{{window},bucketName:"{bucket}"}}){{max{{payloadSize metadataSize}} dimensions{{datetime}}}}
    }}}}}}"""
    req = urllib.request.Request("https://api.cloudflare.com/client/v4/graphql", json.dumps({"query": query}).encode(),
                                 {"authorization": f"Bearer {os.environ.get('CLOUDFLARE_ANALYTICS_TOKEN') or os.environ['CLOUDFLARE_API_TOKEN']}", "content-type": "application/json"})
    try:
        data = json.load(urllib.request.urlopen(req, timeout=60))
    except (OSError, ValueError) as e:
        data = {"errors": str(e)}
    if data.get("errors") or not data.get("data"):
        blind(files, data.get("errors"))
        return
    account = data["data"]["viewer"]["accounts"][0]
    used = lambda names: sum(o["sum"]["requests"] for o in account["ops"] if o["dimensions"]["actionType"] in names)
    a, b = used(CLASS_A), used(CLASS_B)
    stored = sum(account["stored"][0]["max"].values()) if account["stored"] else 0
    print(f"R2 since {start}: {a:,} writes, {b:,} reads, {stored:,} bytes stored; this upload: {files:,} files, {size:,} bytes")
    print(f"this cycle has writes for {room(a, files)} uploads this size (a catalog is about 14,500 files: docs/developing.md)")
    why = verdict(a, b, stored, files, size)
    if why:
        sys.exit(f"not uploading, it would leave R2's free allowance ({why}). Try again after the cycle starts anew.")


if __name__ == "__main__":
    main()
