Feature: Send a signed request and read the answer
  As a developer calling an AWS JSON API
  I want a request signed, sent and its answer read
  So that a 2xx is the reply, any other status is the status and its text, and nothing is swallowed

  Scenario: A 200 answer is the reply and the status
    Given a loopback service answering 200 with {"Item":{"id":{"S":"one"},"n":{"N":"1"}}}
    When I get a DynamoDB item with the body {"TableName":"bench","Key":{"id":{"S":"one"}}}
    Then I get the reply { Item = { id = { S = "one" }, n = { N = "1" } } } and the status 200

  Scenario: The request is a signed POST to the root
    Given a loopback service answering 200 with {}
    When I get a DynamoDB item with the body {"TableName":"bench","Key":{"id":{"S":"one"}}}
    Then the request was a POST to / with the body {"TableName":"bench","Key":{"id":{"S":"one"}}}
    And the request had the header x-amz-target "DynamoDB_20120810.GetItem"
    And the request had the header content-type "application/x-amz-json-1.0"
    And the request was signed correctly for the secret in the config

  Scenario: Any service and target can be called
    Given a loopback service answering 200 with {"QueueUrls":["https://sqs.example/queue"]}
    And the config has content_type = "application/x-amz-json-1.1"
    When I request AmazonSQS.ListQueues of the service sqs with the body {}
    Then I get the reply { QueueUrls = { "https://sqs.example/queue" } } and the status 200
    And the request had the header x-amz-target "AmazonSQS.ListQueues"
    And the request had the header content-type "application/x-amz-json-1.1"
    And the request was signed correctly for the secret in the config

  Scenario: Temporary credentials send and sign the security token
    Given a loopback service answering 200 with {}
    And the config has session_token = "opaque-session"
    When I get a DynamoDB item with the body {}
    Then the request had the header x-amz-security-token "opaque-session"
    And the request was signed correctly for the secret in the config

  Scenario: Without a session token no token header is sent
    Given a loopback service answering 200 with {}
    When I get a DynamoDB item with the body {}
    Then the request had no header x-amz-security-token

  Scenario: The host that was signed is the host that is sent
    Given a loopback service answering 200 with {}
    When I get a DynamoDB item with the body {}
    Then the request was signed correctly for the secret in the config

  Scenario: Null and empty containers in a reply
    Given a loopback service answering 200 with {"none":null,"list":[],"map":{},"yes":true,"n":1.5}
    When I get a DynamoDB item with the body {}
    Then I get the reply { none = aws.null, list = {}, map = {}, yes = true, n = 1.5 } and the status 200

  Scenario Outline: Another status is nil, the status and the text
    Given a loopback service answering <status> with <text>
    When I get a DynamoDB item with the body {}
    Then I get no reply, the status <status> and the text <text>

    Examples:
      | status | text                                                         |
      | 400    | {"__type":"ValidationException","message":"bad key"}         |
      | 403    | {"__type":"UnrecognizedClientException"}                     |
      | 404    | not found                                                    |
      | 500    | {"__type":"InternalServerError"}                             |
      | 503    | try again                                                    |
      | 301    | moved                                                        |

  Scenario: A redirect is not followed
    Given a loopback service answering 307 with elsewhere
    When I get a DynamoDB item with the body {}
    Then I get no reply, the status 307 and the text elsewhere
    And the service received 1 request
