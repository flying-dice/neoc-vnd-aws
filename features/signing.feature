Feature: Sign a JSON request
  As a developer calling an AWS JSON API
  I want the signed headers of a request
  So that AWS accepts it, with no chance of a signature that only I think is right

  Scenario Outline: The signature is the one Botocore makes
    When I sign the Botocore fixture <name>
    Then I get the signature Botocore made

    Examples:
      | name                     |
      | localstack-getitem       |
      | localstack-getitem-token |
      | https-sqs-json11         |
      | empty-body-token         |
      | non-ascii-body           |

  Scenario: A request carries the headers that were signed
    When I sign the Botocore fixture localstack-getitem
    Then the signed headers are content-type, x-amz-date, x-amz-target, authorization

  Scenario: Temporary credentials add the security token
    When I sign the Botocore fixture localstack-getitem-token
    Then the signed headers are content-type, x-amz-date, x-amz-security-token, x-amz-target, authorization

  Scenario: Signing is deterministic
    When I call (function() local c = { endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test" }; local a = aws.sign_json(c, "dynamodb", "T", "{}", "20261204T010203Z"); local b = aws.sign_json(c, "dynamodb", "T", "{}", "20261204T010203Z"); return a.authorization == b.authorization end)()
    Then I get the value true

  Scenario Outline: Anything signed changes the signature
    When I call (function() local c = { endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test" }; local a = aws.sign_json(c, "dynamodb", "T", "{}", "20261204T010203Z"); local b = <changed>; return a.authorization ~= b.authorization end)()
    Then I get the value true

    Examples:
      | changed                                                                                                                                        |
      | aws.sign_json(c, "dynamodb", "T", "{ }", "20261204T010203Z")                                                                                   |
      | aws.sign_json(c, "dynamodb", "U", "{}", "20261204T010203Z")                                                                                    |
      | aws.sign_json(c, "sqs", "T", "{}", "20261204T010203Z")                                                                                         |
      | aws.sign_json(c, "dynamodb", "T", "{}", "20261204T010204Z")                                                                                    |
      | aws.sign_json({ endpoint = "http://localstack:4567", region = "us-east-1", access_key = "test", secret_key = "test" }, "dynamodb", "T", "{}", "20261204T010203Z") |
      | aws.sign_json({ endpoint = "http://localstack:4566", region = "eu-west-1", access_key = "test", secret_key = "test" }, "dynamodb", "T", "{}", "20261204T010203Z") |
      | aws.sign_json({ endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "other" }, "dynamodb", "T", "{}", "20261204T010203Z") |
      | aws.sign_json({ endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test", content_type = "application/x-amz-json-1.1" }, "dynamodb", "T", "{}", "20261204T010203Z") |
      | aws.sign_json({ endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test", session_token = "t" }, "dynamodb", "T", "{}", "20261204T010203Z") |

  Scenario: The body may be a buffer
    When I call (function() local c = { endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test" }; return aws.sign_json(c, "dynamodb", "T", buffer.fromstring("{}"), "20261204T010203Z").authorization == aws.sign_json(c, "dynamodb", "T", "{}", "20261204T010203Z").authorization end)()
    Then I get the value true

  Scenario: Trailing slashes on the endpoint are ignored
    When I call (function() local c = { endpoint = "http://localstack:4566//", region = "us-east-1", access_key = "test", secret_key = "test" }; local d = { endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test" }; return aws.sign_json(c, "dynamodb", "T", "{}", "20261204T010203Z").authorization == aws.sign_json(d, "dynamodb", "T", "{}", "20261204T010203Z").authorization end)()
    Then I get the value true
