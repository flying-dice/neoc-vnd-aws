# Regenerates botocore-sigv4.json: SigV4 signatures made by Botocore (SigV4Auth) for root-path JSON POSTs, at a fixed
# time, from public example credentials (the AWS documentation's AKIDEXAMPLE key, and `test`/`test`). Nothing is sent: the
# signing happens offline. Run in a disposable container: `pip install botocore==1.35.99; python -I botocore-sigv4.py`.
import datetime, json, sys
import botocore
from botocore import auth
from botocore.awsrequest import AWSRequest
from botocore.credentials import Credentials

class FakeDT(datetime.datetime):
    @classmethod
    def utcnow(cls):
        return cls(2026, 12, 4, 1, 2, 3)
    @classmethod
    def now(cls, tz=None):
        return cls(2026, 12, 4, 1, 2, 3, tzinfo=tz)
auth.datetime.datetime = FakeDT

cases = [
 ("localstack-getitem", "http://localstack:4566", "us-east-1", "dynamodb", "DynamoDB_20120810.GetItem", "application/x-amz-json-1.0", None, '{"TableName":"bench","Key":{"id":{"S":"one"}}}'),
 ("localstack-getitem-token", "http://localstack:4566", "us-east-1", "dynamodb", "DynamoDB_20120810.GetItem", "application/x-amz-json-1.0", "opaque-session", '{"TableName":"bench","Key":{"id":{"S":"one"}}}'),
 ("https-sqs-json11", "https://sqs.eu-west-2.amazonaws.com", "eu-west-2", "sqs", "AmazonSQS.ListQueues", "application/x-amz-json-1.1", None, '{}'),
 ("empty-body-token", "https://kms.ap-southeast-2.amazonaws.com", "ap-southeast-2", "kms", "TrentService.ListKeys", "application/x-amz-json-1.1", "FwoGZXIvYXdzEBYaD+/=token", ''),
 ("non-ascii-body", "http://127.0.0.1:8000", "us-west-2", "dynamodb", "DynamoDB_20120810.PutItem", "application/x-amz-json-1.0", None, '{"TableName":"t","Item":{"id":{"S":"Zoë ✓"}}}'),
]
out = []
for name, endpoint, region, service, target, ctype, token, body in cases:
    creds = Credentials("AKIDEXAMPLE", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY" if name not in ("localstack-getitem","localstack-getitem-token") else "test", token)
    if name.startswith("localstack"):
        creds = Credentials("test", "test", token)
    req = AWSRequest(method="POST", url=endpoint + "/", data=body.encode("utf-8"), headers={"Content-Type": ctype, "X-Amz-Target": target})
    auth.SigV4Auth(creds, service, region).add_auth(req)
    out.append(dict(name=name, endpoint=endpoint, region=region, service=service, target=target, content_type=ctype,
        access_key=creds.access_key, secret_key=creds.secret_key, session_token=token, body=body,
        timestamp=req.headers["X-Amz-Date"], authorization=req.headers["Authorization"]))
print(json.dumps(dict(botocore=botocore.__version__, cases=out), indent=1, ensure_ascii=True))
